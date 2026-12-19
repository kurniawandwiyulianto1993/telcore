-- Automated Double-Entry Accounting Sub-Ledger, Chart of Accounts,
-- AR Aging Sales Filter, and Accounting RBAC Permissions (ACC-01, ACC-02, ACC-04).

ALTER TABLE customers
    ADD COLUMN IF NOT EXISTS sales_user_id UUID;

CREATE INDEX IF NOT EXISTS idx_customers_sales_user_id
    ON customers (sales_user_id) WHERE sales_user_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS chart_of_accounts (
    code VARCHAR(32) PRIMARY KEY,
    name VARCHAR(160) NOT NULL,
    category VARCHAR(32) NOT NULL
        CHECK (category IN ('asset', 'liability', 'equity', 'revenue', 'contra_revenue', 'expense')),
    normal_side VARCHAR(8) NOT NULL
        CHECK (normal_side IN ('debit', 'credit')),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Seed standard Indonesian ISP Chart of Accounts
INSERT INTO chart_of_accounts (code, name, category, normal_side) VALUES
    ('1110', 'Kas & Bank', 'asset', 'debit'),
    ('1120', 'Piutang Usaha (AR)', 'asset', 'debit'),
    ('2110', 'PPN Keluaran', 'liability', 'credit'),
    ('2120', 'Deposit Pelanggan', 'liability', 'credit'),
    ('2130', 'Pendapatan Diterima di Muka (Deferred Revenue)', 'liability', 'credit'),
    ('4110', 'Pendapatan Layanan Internet', 'revenue', 'credit'),
    ('4120', 'Retur & Koreksi Penjualan', 'contra_revenue', 'debit')
ON CONFLICT (code) DO NOTHING;

CREATE TABLE IF NOT EXISTS journal_entries (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    entry_number VARCHAR(64) NOT NULL UNIQUE,
    entry_date DATE NOT NULL,
    reference_type VARCHAR(48) NOT NULL
        CHECK (reference_type IN (
            'invoice_issued',
            'payment_received',
            'deposit_applied',
            'credit_note_approved',
            'debit_note_approved',
            'deferred_revenue_recognition'
        )),
    reference_id UUID NOT NULL,
    customer_id UUID REFERENCES customers(id) ON DELETE RESTRICT,
    branch_id UUID REFERENCES branches(id) ON DELETE RESTRICT,
    currency VARCHAR(3) NOT NULL DEFAULT 'IDR',
    description TEXT NOT NULL,
    total_debit NUMERIC(18, 4) NOT NULL CHECK (total_debit > 0),
    total_credit NUMERIC(18, 4) NOT NULL CHECK (total_credit > 0),
    idempotency_key VARCHAR(160) NOT NULL UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_journal_header_balanced CHECK (total_debit = total_credit)
);

CREATE INDEX IF NOT EXISTS idx_journal_entries_date
    ON journal_entries (entry_date DESC, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_journal_entries_reference
    ON journal_entries (reference_type, reference_id);
CREATE INDEX IF NOT EXISTS idx_journal_entries_customer
    ON journal_entries (customer_id) WHERE customer_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS journal_entry_lines (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    journal_entry_id UUID NOT NULL REFERENCES journal_entries(id) ON DELETE RESTRICT,
    account_code VARCHAR(32) NOT NULL REFERENCES chart_of_accounts(code) ON DELETE RESTRICT,
    debit NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (debit >= 0),
    credit NUMERIC(18, 4) NOT NULL DEFAULT 0 CHECK (credit >= 0),
    memo TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_journal_line_one_sided CHECK (
        (debit > 0 AND credit = 0) OR (credit > 0 AND debit = 0)
    )
);

CREATE INDEX IF NOT EXISTS idx_journal_entry_lines_entry
    ON journal_entry_lines (journal_entry_id);
CREATE INDEX IF NOT EXISTS idx_journal_entry_lines_account
    ON journal_entry_lines (account_code);

-- Transaction-level deferred invariant check:
-- guarantees SUM(debit) == SUM(credit) == header total_debit/total_credit at COMMIT.
CREATE OR REPLACE FUNCTION verify_journal_entry_balanced()
RETURNS TRIGGER AS $$
DECLARE
    target_entry_id UUID;
    header_debit NUMERIC(18, 4);
    header_credit NUMERIC(18, 4);
    lines_debit NUMERIC(18, 4);
    lines_credit NUMERIC(18, 4);
    line_count INT;
BEGIN
    IF TG_TABLE_NAME = 'journal_entries' THEN
        target_entry_id := NEW.id;
    ELSE
        target_entry_id := NEW.journal_entry_id;
    END IF;

    SELECT total_debit, total_credit
    INTO header_debit, header_credit
    FROM journal_entries
    WHERE id = target_entry_id;

    SELECT COALESCE(SUM(debit), 0), COALESCE(SUM(credit), 0), COUNT(*)
    INTO lines_debit, lines_credit, line_count
    FROM journal_entry_lines
    WHERE journal_entry_id = target_entry_id;

    IF line_count < 2 THEN
        RAISE EXCEPTION 'journal entry % must have at least 2 lines (found %)', target_entry_id, line_count;
    END IF;

    IF lines_debit <> lines_credit THEN
        RAISE EXCEPTION 'journal entry % is unbalanced: SUM(debit)=% <> SUM(credit)=%',
            target_entry_id, lines_debit, lines_credit;
    END IF;

    IF lines_debit <> header_debit OR lines_credit <> header_credit THEN
        RAISE EXCEPTION 'journal entry % lines total (% / %) does not match header (% / %)',
            target_entry_id, lines_debit, lines_credit, header_debit, header_credit;
    END IF;

    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_journal_entries_balanced ON journal_entries;
CREATE CONSTRAINT TRIGGER trg_journal_entries_balanced
    AFTER INSERT ON journal_entries
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW
    EXECUTE FUNCTION verify_journal_entry_balanced();

DROP TRIGGER IF EXISTS trg_journal_lines_balanced ON journal_entry_lines;
CREATE CONSTRAINT TRIGGER trg_journal_lines_balanced
    AFTER INSERT ON journal_entry_lines
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW
    EXECUTE FUNCTION verify_journal_entry_balanced();

-- Enforce append-only immutability on posted journals
CREATE OR REPLACE FUNCTION prevent_journal_mutation()
RETURNS TRIGGER AS $$
BEGIN
    RAISE EXCEPTION 'posted journal entries and lines are immutable; use reversing entries';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_journal_entries_immutable ON journal_entries;
CREATE TRIGGER trg_journal_entries_immutable
    BEFORE UPDATE OR DELETE ON journal_entries
    FOR EACH ROW
    EXECUTE FUNCTION prevent_journal_mutation();

DROP TRIGGER IF EXISTS trg_journal_entry_lines_immutable ON journal_entry_lines;
CREATE TRIGGER trg_journal_entry_lines_immutable
    BEFORE UPDATE OR DELETE ON journal_entry_lines
    FOR EACH ROW
    EXECUTE FUNCTION prevent_journal_mutation();

-- Seed accounting RBAC permissions
INSERT INTO permissions (code, description) VALUES
    ('accounting:read', 'Read Chart of Accounts, posted journal entries, AR aging, and AR reconciliation'),
    ('accounting:write', 'Post automated double-entry journal entries'),
    ('accounting:export', 'Export journal entries, invoice list, and AR aging to CSV/XLSX')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug IN ('super_admin', 'finance_manager', 'finance_billing')
  AND p.code IN ('accounting:read', 'accounting:write', 'accounting:export')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id FROM roles r, permissions p
WHERE r.slug = 'auditor'
  AND p.code IN ('accounting:read', 'accounting:export')
ON CONFLICT DO NOTHING;
