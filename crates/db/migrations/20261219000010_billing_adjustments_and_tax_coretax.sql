-- Billing Adjustments (Credit Note, Debit Note, SLA Restitution),
-- Flexible Tax Configuration (PPN Inclusive/Exclusive, DPP Nilai Lain),
-- and Coretax / e-Faktur Reporting Permissions (BIL-05, BIL-06).

CREATE TABLE IF NOT EXISTS tax_configurations (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    tax_mode VARCHAR(16) NOT NULL
        CHECK (tax_mode IN ('exclusive', 'inclusive')),
    dpp_mode VARCHAR(24) NOT NULL
        CHECK (dpp_mode IN ('standard', 'nilai_lain')),
    vat_rate NUMERIC(8, 6) NOT NULL
        CHECK (vat_rate >= 0 AND vat_rate <= 1),
    dpp_numerator INT NOT NULL DEFAULT 1
        CHECK (dpp_numerator > 0),
    dpp_denominator INT NOT NULL DEFAULT 1
        CHECK (dpp_denominator > 0),
    credit_note_approval_threshold NUMERIC(18, 4) NOT NULL DEFAULT 500000.0000
        CHECK (credit_note_approval_threshold >= 0),
    seller_npwp VARCHAR(32) NOT NULL DEFAULT '0100000000000000',
    seller_name VARCHAR(160) NOT NULL DEFAULT 'PT Telcore Nusantara',
    effective_from DATE NOT NULL,
    effective_to DATE,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_tax_configurations_active
    ON tax_configurations (is_active, effective_from DESC);

-- Seed default Indonesian PPN configuration (12% on DPP Nilai Lain 11/12 = 11% effective)
INSERT INTO tax_configurations (
    code,
    name,
    tax_mode,
    dpp_mode,
    vat_rate,
    dpp_numerator,
    dpp_denominator,
    credit_note_approval_threshold,
    seller_npwp,
    seller_name,
    effective_from,
    is_active
)
VALUES (
    'PPN_12_NILAI_LAIN',
    'PPN 12% DPP Nilai Lain (11/12)',
    'exclusive',
    'nilai_lain',
    0.120000,
    11,
    12,
    500000.0000,
    '0100000000000000',
    'PT Telcore Nusantara',
    '2025-01-01',
    TRUE
)
ON CONFLICT (code) DO NOTHING;

CREATE TABLE IF NOT EXISTS billing_adjustments (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    note_number VARCHAR(64) NOT NULL UNIQUE,
    invoice_id UUID NOT NULL REFERENCES invoices(id) ON DELETE RESTRICT,
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    adjustment_type VARCHAR(24) NOT NULL
        CHECK (adjustment_type IN ('credit_note', 'debit_note', 'sla_restitution')),
    status VARCHAR(24) NOT NULL
        CHECK (status IN ('pending_approval', 'approved', 'rejected')),
    currency VARCHAR(3) NOT NULL DEFAULT 'IDR',
    amount NUMERIC(18, 4) NOT NULL CHECK (amount > 0),
    reason TEXT NOT NULL,
    sla_target_percent NUMERIC(6, 3),
    sla_downtime_minutes INT,
    sla_period_minutes INT,
    requires_manager_approval BOOLEAN NOT NULL DEFAULT FALSE,
    approval_threshold_snapshot NUMERIC(18, 4) NOT NULL,
    idempotency_key VARCHAR(160) NOT NULL UNIQUE,
    created_by UUID,
    approved_by UUID,
    approved_at TIMESTAMPTZ,
    approval_notes TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_billing_adjustments_invoice_id
    ON billing_adjustments (invoice_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_billing_adjustments_customer_id
    ON billing_adjustments (customer_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_billing_adjustments_status
    ON billing_adjustments (status);

-- Enforce immutable accounting on billing_adjustments:
-- no DELETE, no mutation of financial/identity columns, and no status change after terminal approval/rejection.
CREATE OR REPLACE FUNCTION prevent_billing_adjustment_mutation()
RETURNS TRIGGER AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'billing_adjustments is immutable; DELETE is forbidden';
    END IF;

    IF NEW.note_number IS DISTINCT FROM OLD.note_number
        OR NEW.invoice_id IS DISTINCT FROM OLD.invoice_id
        OR NEW.customer_id IS DISTINCT FROM OLD.customer_id
        OR NEW.adjustment_type IS DISTINCT FROM OLD.adjustment_type
        OR NEW.currency IS DISTINCT FROM OLD.currency
        OR NEW.amount IS DISTINCT FROM OLD.amount
        OR NEW.idempotency_key IS DISTINCT FROM OLD.idempotency_key
    THEN
        RAISE EXCEPTION 'billing_adjustments financial and identity fields are immutable';
    END IF;

    IF OLD.status IN ('approved', 'rejected') AND NEW.status IS DISTINCT FROM OLD.status THEN
        RAISE EXCEPTION 'billing_adjustments terminal status (%) cannot be modified', OLD.status;
    END IF;

    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_billing_adjustments_immutable ON billing_adjustments;
CREATE TRIGGER trg_billing_adjustments_immutable
    BEFORE UPDATE OR DELETE ON billing_adjustments
    FOR EACH ROW
    EXECUTE FUNCTION prevent_billing_adjustment_mutation();

-- Seed finance_manager role for manager-level Credit Note approval separation of duties
INSERT INTO roles (slug, name, is_read_only) VALUES
    ('finance_manager', 'Finance Manager', FALSE)
ON CONFLICT (slug) DO NOTHING;

-- Seed adjustment and tax permissions
INSERT INTO permissions (code, description) VALUES
    ('adjustment:read', 'Read credit notes, debit notes, SLA restitution, and invoice receivable summaries'),
    ('adjustment:write', 'Issue credit notes, debit notes, and SLA restitution adjustments'),
    ('adjustment:approve', 'Approve or reject pending high-value credit notes above threshold'),
    ('tax:read', 'Read tax configurations and tax sub-ledger summaries'),
    ('tax:write', 'Create or update flexible tax configurations'),
    ('tax:export', 'Export Coretax / e-Faktur tax files')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('super_admin', 'finance_manager')
  AND p.code IN (
      'billing:read', 'billing:run',
      'payment:read', 'payment:write', 'payment:verify',
      'adjustment:read', 'adjustment:write', 'adjustment:approve',
      'tax:read', 'tax:write', 'tax:export'
  )
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'finance_billing'
  AND p.code IN ('adjustment:read', 'adjustment:write', 'tax:read', 'tax:export')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'sales_cs'
  AND p.code IN ('adjustment:read', 'adjustment:write')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'auditor'
  AND p.code IN ('adjustment:read', 'tax:read')
ON CONFLICT DO NOTHING;
