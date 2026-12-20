-- Procurement 3-Way Matching, Vendor Price/Lead-Time History, Manufacturer Warranty & Distributor RMA,
-- Reorder Point Alerts, and Barcode Stock Opname with Adjustment Journals (INV-06, INV-07, INV-08, INV-09, Issue #27).

-- 1. Seed COA 5130 for Stock Opname Variance & extend journal_entries reference_type
INSERT INTO chart_of_accounts (code, name, category, normal_side) VALUES
    ('5130', 'Selisih Stock Opname Persediaan', 'expense', 'debit')
ON CONFLICT (code) DO NOTHING;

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
        'cpe_replacement_penalty',
        'inventory_opname_adjustment'
    ));

-- 2. Vendor Bills & Automatic 3-Way Matching (INV-06)
CREATE TABLE IF NOT EXISTS vendor_bills (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    bill_number VARCHAR(64) NOT NULL UNIQUE,
    purchase_order_id UUID NOT NULL REFERENCES purchase_orders(id) ON DELETE RESTRICT,
    vendor_name VARCHAR(160) NOT NULL,
    po_ordered_qty NUMERIC(18, 4) NOT NULL CHECK (po_ordered_qty > 0),
    gr_received_qty NUMERIC(18, 4) NOT NULL CHECK (gr_received_qty >= 0),
    billed_qty NUMERIC(18, 4) NOT NULL CHECK (billed_qty > 0),
    po_unit_cost NUMERIC(18, 4) NOT NULL CHECK (po_unit_cost >= 0),
    billed_unit_cost NUMERIC(18, 4) NOT NULL CHECK (billed_unit_cost >= 0),
    qty_variance NUMERIC(18, 4) NOT NULL DEFAULT 0,
    unit_price_variance NUMERIC(18, 4) NOT NULL DEFAULT 0,
    total_variance NUMERIC(18, 4) NOT NULL DEFAULT 0,
    billed_total NUMERIC(18, 4) NOT NULL CHECK (billed_total >= 0),
    match_status VARCHAR(32) NOT NULL
        CHECK (match_status IN ('matched', 'needs_review', 'approved_for_payment', 'rejected')),
    discrepancy_reasons JSONB NOT NULL DEFAULT '[]'::jsonb,
    submitted_by UUID REFERENCES users(id) ON DELETE SET NULL,
    reviewed_by UUID REFERENCES users(id) ON DELETE SET NULL,
    reviewed_at TIMESTAMPTZ,
    review_notes TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_vendor_bills_po_status
    ON vendor_bills (purchase_order_id, match_status, created_at DESC);

-- 3. Vendor Price & Lead Time Evaluation History (INV-06)
CREATE TABLE IF NOT EXISTS vendor_price_history (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    vendor_name VARCHAR(160) NOT NULL,
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    purchase_order_id UUID NOT NULL REFERENCES purchase_orders(id) ON DELETE RESTRICT,
    unit_cost NUMERIC(18, 4) NOT NULL CHECK (unit_cost >= 0),
    lead_time_days INT NOT NULL DEFAULT 0 CHECK (lead_time_days >= 0),
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_vendor_price_history_item_vendor
    ON vendor_price_history (item_id, vendor_name, recorded_at DESC);

-- 4. Manufacturer Warranty Tracking per Serialized Device & Distributor RMA Tickets (INV-07)
ALTER TABLE serialized_devices
    ADD COLUMN IF NOT EXISTS warranty_start_date DATE,
    ADD COLUMN IF NOT EXISTS warranty_end_date DATE,
    ADD COLUMN IF NOT EXISTS manufacturer_name VARCHAR(120),
    ADD COLUMN IF NOT EXISTS distributor_name VARCHAR(160);

CREATE TABLE IF NOT EXISTS rma_tickets (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    rma_number VARCHAR(64) NOT NULL UNIQUE,
    serialized_device_id UUID NOT NULL REFERENCES serialized_devices(id) ON DELETE RESTRICT,
    distributor_name VARCHAR(160) NOT NULL,
    fault_description TEXT NOT NULL,
    warranty_status VARCHAR(24) NOT NULL
        CHECK (warranty_status IN ('active', 'expired', 'unregistered')),
    status VARCHAR(32) NOT NULL DEFAULT 'requested'
        CHECK (status IN ('requested', 'shipped_to_distributor', 'in_repair', 'replacement_received', 'closed', 'rejected')),
    replacement_device_id UUID REFERENCES serialized_devices(id) ON DELETE SET NULL,
    replacement_serial_number VARCHAR(64),
    notes TEXT,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    shipped_at TIMESTAMPTZ,
    received_at TIMESTAMPTZ,
    closed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_rma_tickets_device_status
    ON rma_tickets (serialized_device_id, status, created_at DESC);

-- 5. Reorder Point Policies & Automated Procurement Alerts (INV-08)
CREATE TABLE IF NOT EXISTS inventory_reorder_policies (
    warehouse_id UUID NOT NULL REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    min_stock_qty NUMERIC(18, 4) NOT NULL CHECK (min_stock_qty > 0),
    reorder_qty NUMERIC(18, 4) NOT NULL CHECK (reorder_qty > 0),
    notify_channel VARCHAR(32) NOT NULL DEFAULT 'procurement_queue',
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (warehouse_id, item_id)
);

CREATE TABLE IF NOT EXISTS inventory_reorder_alerts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    warehouse_id UUID NOT NULL REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    current_qty NUMERIC(18, 4) NOT NULL CHECK (current_qty >= 0),
    min_stock_qty NUMERIC(18, 4) NOT NULL CHECK (min_stock_qty > 0),
    shortage_qty NUMERIC(18, 4) NOT NULL CHECK (shortage_qty > 0),
    suggested_reorder_qty NUMERIC(18, 4) NOT NULL CHECK (suggested_reorder_qty > 0),
    status VARCHAR(24) NOT NULL DEFAULT 'open'
        CHECK (status IN ('open', 'acknowledged', 'resolved')),
    outbox_subject VARCHAR(160) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_inventory_reorder_alerts_open
    ON inventory_reorder_alerts (warehouse_id, item_id, status, created_at DESC);

-- 6. Barcode Stock Opname & Adjustment Journal Link (INV-09)
CREATE TABLE IF NOT EXISTS stock_opname_sessions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    opname_number VARCHAR(64) NOT NULL UNIQUE,
    warehouse_id UUID NOT NULL REFERENCES inventory_warehouses(id) ON DELETE RESTRICT,
    status VARCHAR(24) NOT NULL DEFAULT 'finalized'
        CHECK (status IN ('draft', 'finalized')),
    notes TEXT,
    journal_entry_id UUID REFERENCES journal_entries(id) ON DELETE RESTRICT,
    performed_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS stock_opname_lines (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    session_id UUID NOT NULL REFERENCES stock_opname_sessions(id) ON DELETE CASCADE,
    item_id UUID NOT NULL REFERENCES inventory_items(id) ON DELETE RESTRICT,
    scanned_barcodes JSONB NOT NULL DEFAULT '[]'::jsonb,
    system_qty NUMERIC(18, 4) NOT NULL CHECK (system_qty >= 0),
    counted_qty NUMERIC(18, 4) NOT NULL CHECK (counted_qty >= 0),
    variance_qty NUMERIC(18, 4) NOT NULL,
    unit_cost NUMERIC(18, 4) NOT NULL CHECK (unit_cost >= 0),
    variance_value NUMERIC(18, 4) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_stock_opname_lines_session
    ON stock_opname_lines (session_id);
