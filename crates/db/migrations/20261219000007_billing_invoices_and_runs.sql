-- Billing Engine Otomatis: Recurring, Prorata rust_decimal & Idempotency (BIL-01).

ALTER TABLE subscriptions
    ADD COLUMN IF NOT EXISTS billing_model VARCHAR(16) NOT NULL DEFAULT 'prepaid'
        CHECK (billing_model IN ('prepaid', 'postpaid')),
    ADD COLUMN IF NOT EXISTS billing_cycle_type VARCHAR(24) NOT NULL DEFAULT 'calendar_first'
        CHECK (billing_cycle_type IN ('calendar_first', 'anniversary')),
    ADD COLUMN IF NOT EXISTS billing_day SMALLINT NOT NULL DEFAULT 1
        CHECK (billing_day BETWEEN 1 AND 31),
    ADD COLUMN IF NOT EXISTS otc_billed BOOLEAN NOT NULL DEFAULT FALSE;

CREATE INDEX IF NOT EXISTS idx_subscriptions_active_billing
    ON subscriptions (status, id)
    WHERE status = 'active';

CREATE TABLE IF NOT EXISTS billing_runs (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    run_date DATE NOT NULL,
    trace_id VARCHAR(128) NOT NULL,
    status VARCHAR(24) NOT NULL DEFAULT 'running'
        CHECK (status IN ('running', 'completed', 'failed')),
    eligible_count INT NOT NULL DEFAULT 0 CHECK (eligible_count >= 0),
    created_count INT NOT NULL DEFAULT 0 CHECK (created_count >= 0),
    skipped_duplicate_count INT NOT NULL DEFAULT 0 CHECK (skipped_duplicate_count >= 0),
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_billing_runs_run_date ON billing_runs (run_date DESC, started_at DESC);

CREATE TABLE IF NOT EXISTS invoices (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    invoice_number VARCHAR(64) NOT NULL UNIQUE,
    billing_run_id UUID REFERENCES billing_runs(id) ON DELETE SET NULL,
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    idempotency_key VARCHAR(128) NOT NULL UNIQUE,
    billing_model VARCHAR(16) NOT NULL
        CHECK (billing_model IN ('prepaid', 'postpaid')),
    billing_cycle_type VARCHAR(24) NOT NULL
        CHECK (billing_cycle_type IN ('calendar_first', 'anniversary')),
    period_start DATE NOT NULL,
    period_end DATE NOT NULL,
    issue_date DATE NOT NULL,
    due_date DATE NOT NULL,
    currency VARCHAR(3) NOT NULL DEFAULT 'IDR',
    subtotal_amount NUMERIC(18, 4) NOT NULL CHECK (subtotal_amount >= 0),
    discount_amount NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (discount_amount >= 0),
    total_amount NUMERIC(18, 4) NOT NULL CHECK (total_amount >= 0),
    status VARCHAR(24) NOT NULL DEFAULT 'issued'
        CHECK (status IN ('issued', 'partially_paid', 'paid', 'overdue', 'void')),
    is_prorated BOOLEAN NOT NULL DEFAULT FALSE,
    billable_days INT NOT NULL CHECK (billable_days >= 0),
    cycle_days INT NOT NULL CHECK (cycle_days > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (period_end >= period_start),
    CHECK (due_date >= issue_date)
);

CREATE INDEX IF NOT EXISTS idx_invoices_subscription_period
    ON invoices (subscription_id, period_start DESC);
CREATE INDEX IF NOT EXISTS idx_invoices_customer_created
    ON invoices (customer_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_invoices_billing_run_id
    ON invoices (billing_run_id);

CREATE TABLE IF NOT EXISTS invoice_items (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    invoice_id UUID NOT NULL REFERENCES invoices(id) ON DELETE RESTRICT,
    item_kind VARCHAR(32) NOT NULL
        CHECK (item_kind IN ('package_mrc', 'package_otc', 'addon_mrc', 'addon_otc', 'discount')),
    description VARCHAR(255) NOT NULL,
    quantity INT NOT NULL DEFAULT 1 CHECK (quantity > 0),
    unit_amount NUMERIC(18, 4) NOT NULL,
    line_amount NUMERIC(18, 4) NOT NULL,
    is_prorated BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_invoice_items_invoice_id ON invoice_items (invoice_id);

-- Domain Invariant #3: Issued invoice amounts and period metadata are immutable.
CREATE OR REPLACE FUNCTION prevent_invoice_financial_mutation()
RETURNS TRIGGER AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'invoices cannot be deleted; use credit or debit notes for adjustments';
    END IF;

    IF NEW.invoice_number IS DISTINCT FROM OLD.invoice_number
        OR NEW.subscription_id IS DISTINCT FROM OLD.subscription_id
        OR NEW.customer_id IS DISTINCT FROM OLD.customer_id
        OR NEW.idempotency_key IS DISTINCT FROM OLD.idempotency_key
        OR NEW.period_start IS DISTINCT FROM OLD.period_start
        OR NEW.period_end IS DISTINCT FROM OLD.period_end
        OR NEW.currency IS DISTINCT FROM OLD.currency
        OR NEW.subtotal_amount IS DISTINCT FROM OLD.subtotal_amount
        OR NEW.discount_amount IS DISTINCT FROM OLD.discount_amount
        OR NEW.total_amount IS DISTINCT FROM OLD.total_amount
    THEN
        RAISE EXCEPTION 'issued invoice financial fields are immutable; use credit or debit notes';
    END IF;

    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_invoices_immutable_financials ON invoices;
CREATE TRIGGER trg_invoices_immutable_financials
    BEFORE UPDATE OR DELETE ON invoices
    FOR EACH ROW
    EXECUTE FUNCTION prevent_invoice_financial_mutation();

-- Seed billing permissions
INSERT INTO permissions (code, description) VALUES
    ('billing:read', 'Read billing runs and generated invoices'),
    ('billing:run', 'Trigger scheduled or manual billing batch runs')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('super_admin', 'finance_billing')
  AND p.code IN ('billing:read', 'billing:run')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'auditor'
  AND p.code = 'billing:read'
ON CONFLICT DO NOTHING;
