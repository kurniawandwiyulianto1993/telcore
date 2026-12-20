-- Issue #31: Full General Ledger, Period Closing, Accounts Payable (AP),
-- Fixed Assets & Monthly Depreciation, and HR Operational & 24/7 NOC Shifts

-- 1. Seed additional Chart of Accounts for Full GL, AP, Equity & Fixed Assets
INSERT INTO chart_of_accounts (code, name, category, normal_side) VALUES
    ('1210', 'Aset Tetap Jaringan & Peralatan', 'asset', 'debit'),
    ('1290', 'Akumulasi Penyusutan Aset Tetap', 'asset', 'credit'),
    ('2150', 'Hutang Usaha (AP)', 'liability', 'credit'),
    ('3110', 'Modal Disetor', 'equity', 'credit'),
    ('3210', 'Laba Ditahan', 'equity', 'credit'),
    ('5210', 'Beban Penyusutan Aset Tetap', 'expense', 'debit'),
    ('5220', 'Beban Operasional & Umum', 'expense', 'debit')
ON CONFLICT (code) DO NOTHING;

-- 2. Expand journal_entries.reference_type constraint for Full GL & Fixed Assets
ALTER TABLE journal_entries DROP CONSTRAINT IF EXISTS journal_entries_reference_type_check;
ALTER TABLE journal_entries ADD CONSTRAINT journal_entries_reference_type_check
CHECK (reference_type::text = ANY (ARRAY[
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
    'inventory_opname_adjustment',
    'manual_journal',
    'ap_bill_recorded',
    'ap_bill_paid',
    'fixed_asset_acquired',
    'fixed_asset_depreciation'
]::text[]));

-- 3. Accounting Period Closing (Tutup Buku) + DB-level Guard Trigger
CREATE TABLE IF NOT EXISTS accounting_periods (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    period_ym VARCHAR(7) NOT NULL UNIQUE,
    start_date DATE NOT NULL,
    end_date DATE NOT NULL,
    status VARCHAR(16) NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'closed')),
    closed_by UUID REFERENCES users(id),
    closed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (end_date >= start_date)
);

CREATE OR REPLACE FUNCTION prevent_posting_to_closed_period()
RETURNS TRIGGER AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM accounting_periods
        WHERE status = 'closed'
          AND NEW.entry_date BETWEEN start_date AND end_date
    ) THEN
        RAISE EXCEPTION 'accounting period is closed for entry_date %', NEW.entry_date
            USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_journal_entries_closed_period ON journal_entries;
CREATE TRIGGER trg_journal_entries_closed_period
    BEFORE INSERT ON journal_entries
    FOR EACH ROW
    EXECUTE FUNCTION prevent_posting_to_closed_period();

-- 4. Accounts Payable (AP) Bills
CREATE TABLE IF NOT EXISTS ap_bills (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    bill_number VARCHAR(64) NOT NULL UNIQUE,
    vendor_name VARCHAR(160) NOT NULL,
    expense_account_code VARCHAR(32) NOT NULL REFERENCES chart_of_accounts(code) ON DELETE RESTRICT,
    bill_date DATE NOT NULL,
    due_date DATE NOT NULL,
    amount NUMERIC(18,4) NOT NULL CHECK (amount > 0),
    status VARCHAR(24) NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'paid')),
    accrual_journal_entry_id UUID REFERENCES journal_entries(id),
    payment_journal_entry_id UUID REFERENCES journal_entries(id),
    paid_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (due_date >= bill_date)
);

-- 5. Fixed Assets & Monthly Depreciation
CREATE TABLE IF NOT EXISTS fixed_assets (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    asset_code VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    asset_category VARCHAR(32) NOT NULL CHECK (asset_category IN ('olt', 'core_router', 'server', 'backbone_cable', 'vehicle', 'other')),
    acquisition_date DATE NOT NULL,
    acquisition_cost NUMERIC(18,4) NOT NULL CHECK (acquisition_cost > 0),
    salvage_value NUMERIC(18,4) NOT NULL DEFAULT 0 CHECK (salvage_value >= 0),
    useful_life_months INT NOT NULL CHECK (useful_life_months > 0),
    accumulated_depreciation NUMERIC(18,4) NOT NULL DEFAULT 0 CHECK (accumulated_depreciation >= 0),
    net_book_value NUMERIC(18,4) NOT NULL CHECK (net_book_value >= 0),
    status VARCHAR(24) NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'fully_depreciated', 'disposed')),
    acquisition_journal_entry_id UUID REFERENCES journal_entries(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS fixed_asset_depreciations (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    asset_id UUID NOT NULL REFERENCES fixed_assets(id) ON DELETE RESTRICT,
    period_ym VARCHAR(7) NOT NULL,
    depreciation_date DATE NOT NULL,
    depreciation_amount NUMERIC(18,4) NOT NULL CHECK (depreciation_amount > 0),
    journal_entry_id UUID NOT NULL REFERENCES journal_entries(id) ON DELETE RESTRICT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (asset_id, period_ym)
);

-- 6. HR Operational, 24/7 NOC Shift Scheduling & Attendance
CREATE TABLE IF NOT EXISTS hr_employees (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    employee_code VARCHAR(32) NOT NULL UNIQUE,
    user_id UUID REFERENCES users(id),
    full_name VARCHAR(160) NOT NULL,
    department VARCHAR(32) NOT NULL CHECK (department IN ('noc', 'field_ops', 'finance', 'sales', 'management')),
    role_title VARCHAR(100) NOT NULL,
    base_salary NUMERIC(18,4) NOT NULL CHECK (base_salary >= 0),
    hourly_overtime_rate NUMERIC(18,4) NOT NULL DEFAULT 0 CHECK (hourly_overtime_rate >= 0),
    psb_incentive_rate NUMERIC(18,4) NOT NULL DEFAULT 0 CHECK (psb_incentive_rate >= 0),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS hr_shift_schedules (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    employee_id UUID NOT NULL REFERENCES hr_employees(id) ON DELETE RESTRICT,
    shift_date DATE NOT NULL,
    shift_code VARCHAR(16) NOT NULL CHECK (shift_code IN ('pagi', 'siang', 'malam')),
    start_time VARCHAR(5) NOT NULL,
    end_time VARCHAR(5) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (employee_id, shift_date, shift_code)
);

CREATE TABLE IF NOT EXISTS hr_attendances (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    employee_id UUID NOT NULL REFERENCES hr_employees(id) ON DELETE RESTRICT,
    shift_schedule_id UUID REFERENCES hr_shift_schedules(id) ON DELETE SET NULL,
    attendance_date DATE NOT NULL,
    status VARCHAR(16) NOT NULL CHECK (status IN ('present', 'late', 'absent', 'leave')),
    overtime_hours NUMERIC(6,2) NOT NULL DEFAULT 0 CHECK (overtime_hours >= 0),
    psb_installations_count INT NOT NULL DEFAULT 0 CHECK (psb_installations_count >= 0),
    notes TEXT NOT NULL DEFAULT '',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (employee_id, attendance_date)
);

-- 7. Seed RBAC permissions for Full GL & HR
INSERT INTO permissions (code, description) VALUES
    ('accounting:write', 'Post manual journals, AP bills, fixed assets, depreciation, and close periods'),
    ('hr:read', 'Read HR employees, 24/7 NOC shifts, attendance, and payroll recap'),
    ('hr:write', 'Manage HR employees, 24/7 NOC shifts, and attendance records')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN ('accounting:write', 'hr:read', 'hr:write')
WHERE r.slug IN ('super_admin', 'finance_manager')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'hr:read'
WHERE r.slug = 'auditor'
ON CONFLICT DO NOTHING;
