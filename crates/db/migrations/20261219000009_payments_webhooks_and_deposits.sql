-- Payment Gateway Channels (VA & QRIS), Webhook Reconciliation, Manual Payments,
-- Partial Payments & Customer Deposit Ledger (BIL-03, BIL-04).

ALTER TABLE invoices
    ADD COLUMN IF NOT EXISTS paid_amount NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (paid_amount >= 0),
    ADD COLUMN IF NOT EXISTS deposit_applied_amount NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (deposit_applied_amount >= 0);

CREATE TABLE IF NOT EXISTS invoice_payment_channels (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    invoice_id UUID NOT NULL REFERENCES invoices(id) ON DELETE RESTRICT,
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    channel VARCHAR(32) NOT NULL
        CHECK (channel IN ('va_static', 'va_dynamic', 'qris')),
    provider VARCHAR(64) NOT NULL,
    bank_code VARCHAR(32),
    account_or_payload TEXT NOT NULL,
    expected_amount NUMERIC(18, 4) CHECK (expected_amount IS NULL OR expected_amount >= 0),
    expires_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (invoice_id, channel)
);

CREATE INDEX IF NOT EXISTS idx_invoice_payment_channels_invoice_id
    ON invoice_payment_channels (invoice_id);

CREATE TABLE IF NOT EXISTS payments (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    invoice_id UUID NOT NULL REFERENCES invoices(id) ON DELETE RESTRICT,
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    channel VARCHAR(32) NOT NULL
        CHECK (channel IN ('va_static', 'va_dynamic', 'qris', 'manual_bank_transfer', 'customer_deposit')),
    amount NUMERIC(18, 4) NOT NULL CHECK (amount > 0),
    applied_amount NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (applied_amount >= 0),
    overpayment_amount NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (overpayment_amount >= 0),
    currency VARCHAR(3) NOT NULL DEFAULT 'IDR',
    status VARCHAR(24) NOT NULL
        CHECK (status IN ('pending_verification', 'settled', 'rejected')),
    idempotency_key VARCHAR(160) NOT NULL UNIQUE,
    external_reference VARCHAR(160),
    bank_name VARCHAR(96),
    proof_storage_key TEXT,
    verified_by UUID,
    verified_at TIMESTAMPTZ,
    verification_notes TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_payments_invoice_id ON payments (invoice_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_payments_customer_id ON payments (customer_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_payments_status ON payments (status);

-- Append-only customer deposit ledger for overpayments and automatic next-bill offsets
CREATE TABLE IF NOT EXISTS customer_deposit_ledger (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    invoice_id UUID REFERENCES invoices(id) ON DELETE RESTRICT,
    payment_id UUID REFERENCES payments(id) ON DELETE RESTRICT,
    entry_type VARCHAR(32) NOT NULL
        CHECK (entry_type IN ('credit_overpayment', 'debit_invoice_offset')),
    amount NUMERIC(18, 4) NOT NULL CHECK (amount > 0),
    balance_after NUMERIC(18, 4) NOT NULL CHECK (balance_after >= 0),
    currency VARCHAR(3) NOT NULL DEFAULT 'IDR',
    idempotency_key VARCHAR(160) NOT NULL UNIQUE,
    notes TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_customer_deposit_ledger_customer
    ON customer_deposit_ledger (customer_id, created_at DESC, id DESC);

-- Prevent mutation/deletion of append-only customer_deposit_ledger rows
CREATE OR REPLACE FUNCTION prevent_deposit_ledger_mutation()
RETURNS TRIGGER AS $$
BEGIN
    RAISE EXCEPTION 'customer_deposit_ledger is append-only; UPDATE and DELETE are forbidden';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_customer_deposit_ledger_append_only ON customer_deposit_ledger;
CREATE TRIGGER trg_customer_deposit_ledger_append_only
    BEFORE UPDATE OR DELETE ON customer_deposit_ledger
    FOR EACH ROW
    EXECUTE FUNCTION prevent_deposit_ledger_mutation();

-- Seed payment permissions
INSERT INTO permissions (code, description) VALUES
    ('payment:read', 'Read invoice payment channels, payments, and customer deposit balances'),
    ('payment:write', 'Create payment channels and submit manual bank transfer proofs'),
    ('payment:verify', 'Verify or reject manual bank transfer payments (Finance)')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('super_admin', 'finance_billing')
  AND p.code IN ('payment:read', 'payment:write', 'payment:verify')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'sales_cs'
  AND p.code IN ('payment:read', 'payment:write')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'auditor'
  AND p.code = 'payment:read'
ON CONFLICT DO NOTHING;
