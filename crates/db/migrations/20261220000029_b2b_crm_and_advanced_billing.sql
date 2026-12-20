-- Issue #29: B2B CRM (Quotations, Partners/Commissions, Churn Risk) &
-- Advanced Billing (Multi-Currency FX, Split/Consolidated Billing, Promos, Auto-Debit, Bank Statement Reconciliation)

CREATE TABLE IF NOT EXISTS b2b_quotations (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    quote_number VARCHAR(64) NOT NULL,
    version INT NOT NULL CHECK (version >= 1),
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    currency VARCHAR(3) NOT NULL DEFAULT 'IDR',
    valid_until DATE NOT NULL,
    items_json JSONB NOT NULL,
    subtotal NUMERIC(18,4) NOT NULL CHECK (subtotal >= 0),
    discount_total NUMERIC(18,4) NOT NULL DEFAULT 0 CHECK (discount_total >= 0),
    net_total NUMERIC(18,4) NOT NULL CHECK (net_total >= 0),
    status VARCHAR(24) NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'sent', 'converted', 'expired')),
    created_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (quote_number, version)
);

CREATE TABLE IF NOT EXISTS b2b_contracts (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    contract_number VARCHAR(64) NOT NULL UNIQUE,
    quotation_id UUID NOT NULL REFERENCES b2b_quotations(id) ON DELETE RESTRICT,
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    currency VARCHAR(3) NOT NULL DEFAULT 'IDR',
    total_value NUMERIC(18,4) NOT NULL CHECK (total_value >= 0),
    start_date DATE NOT NULL,
    end_date DATE NOT NULL,
    status VARCHAR(24) NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'terminated')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (end_date >= start_date)
);

CREATE TABLE IF NOT EXISTS sales_partners (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(32) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    partner_type VARCHAR(24) NOT NULL CHECK (partner_type IN ('reseller', 'sales_agent', 'affiliate')),
    commission_percent NUMERIC(6,2) NOT NULL CHECK (commission_percent >= 0 AND commission_percent <= 100),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS partner_commissions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    partner_id UUID NOT NULL REFERENCES sales_partners(id) ON DELETE RESTRICT,
    contract_id UUID REFERENCES b2b_contracts(id),
    invoice_id UUID REFERENCES invoices(id),
    deal_amount NUMERIC(18,4) NOT NULL CHECK (deal_amount >= 0),
    commission_percent NUMERIC(6,2) NOT NULL CHECK (commission_percent >= 0 AND commission_percent <= 100),
    commission_amount NUMERIC(18,4) NOT NULL CHECK (commission_amount >= 0),
    status VARCHAR(24) NOT NULL DEFAULT 'accrued' CHECK (status IN ('accrued', 'paid')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS fx_rates (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    currency VARCHAR(3) NOT NULL,
    effective_date DATE NOT NULL,
    transaction_rate NUMERIC(18,4) NOT NULL CHECK (transaction_rate > 0),
    tax_rate NUMERIC(18,4) NOT NULL CHECK (tax_rate > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (currency, effective_date)
);

CREATE TABLE IF NOT EXISTS billing_groups (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(64) NOT NULL UNIQUE,
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    mode VARCHAR(24) NOT NULL CHECK (mode IN ('consolidated', 'split')),
    name VARCHAR(160) NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS billing_group_members (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    billing_group_id UUID NOT NULL REFERENCES billing_groups(id) ON DELETE CASCADE,
    subscription_id UUID REFERENCES subscriptions(id) ON DELETE RESTRICT,
    cost_center_code VARCHAR(64) NOT NULL,
    share_percent NUMERIC(6,2) NOT NULL DEFAULT 100 CHECK (share_percent > 0 AND share_percent <= 100),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS promo_campaigns (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    discount_percent NUMERIC(6,2) CHECK (discount_percent IS NULL OR (discount_percent >= 0 AND discount_percent <= 100)),
    discount_amount NUMERIC(18,4) CHECK (discount_amount IS NULL OR discount_amount >= 0),
    duration_months INT NOT NULL CHECK (duration_months >= 1),
    min_amount NUMERIC(18,4) NOT NULL DEFAULT 0 CHECK (min_amount >= 0),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS subscription_promos (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    promo_id UUID NOT NULL REFERENCES promo_campaigns(id) ON DELETE RESTRICT,
    months_applied INT NOT NULL DEFAULT 0 CHECK (months_applied >= 0),
    status VARCHAR(24) NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'expired')),
    applied_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expired_at TIMESTAMPTZ,
    UNIQUE (subscription_id, promo_id)
);

CREATE TABLE IF NOT EXISTS autodebit_mandates (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    provider VARCHAR(64) NOT NULL,
    account_masked VARCHAR(64) NOT NULL,
    max_debit_amount NUMERIC(18,4) NOT NULL CHECK (max_debit_amount > 0),
    status VARCHAR(24) NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'revoked')),
    authorized_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS bank_statement_imports (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    bank_name VARCHAR(80) NOT NULL,
    format VARCHAR(16) NOT NULL CHECK (format IN ('csv', 'mt940')),
    filename VARCHAR(255) NOT NULL,
    total_lines INT NOT NULL DEFAULT 0,
    matched_lines INT NOT NULL DEFAULT 0,
    imported_by UUID REFERENCES users(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS bank_statement_lines (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    import_id UUID NOT NULL REFERENCES bank_statement_imports(id) ON DELETE CASCADE,
    value_date DATE NOT NULL,
    amount NUMERIC(18,4) NOT NULL CHECK (amount >= 0),
    is_credit BOOLEAN NOT NULL,
    reference TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    suggested_invoice_id UUID REFERENCES invoices(id),
    match_confidence VARCHAR(16),
    match_reason TEXT,
    status VARCHAR(24) NOT NULL DEFAULT 'unmatched' CHECK (status IN ('unmatched', 'suggested', 'confirmed')),
    confirmed_by UUID REFERENCES users(id),
    confirmed_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_bank_statement_lines_import ON bank_statement_lines (import_id, status);

-- Seed RBAC permissions for B2B CRM & Advanced Billing
INSERT INTO permissions (code, description) VALUES
    ('b2b:read', 'Read B2B quotations, partners, FX rates, promos, and bank reconciliation'),
    ('b2b:write', 'Manage B2B quotations, partners, FX rates, promos, auto-debit, and bank reconciliation')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN ('b2b:read', 'b2b:write')
WHERE r.slug IN ('super_admin', 'finance_manager', 'sales_cs')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'b2b:read'
WHERE r.slug = 'auditor'
ON CONFLICT DO NOTHING;
