-- Customer Self-Service Portal (PWA) with strict account isolation & anti-IDOR (CRM-08, Issue #26).

-- 1. Bind end-customer portal user accounts strictly to a single customer_id
ALTER TABLE users
    ADD COLUMN IF NOT EXISTS customer_id UUID REFERENCES customers(id) ON DELETE SET NULL;

CREATE UNIQUE INDEX IF NOT EXISTS idx_users_customer_id_unique
    ON users (customer_id)
    WHERE customer_id IS NOT NULL;

-- 2. Dedicated customer_portal role with ONLY portal:self_service permission (zero staff permissions)
INSERT INTO roles (slug, name, is_read_only)
VALUES ('customer_portal', 'Customer Self-Service Portal', FALSE)
ON CONFLICT (slug) DO NOTHING;

INSERT INTO permissions (code, description)
VALUES ('portal:self_service', 'Access own customer self-service portal (invoices, VA/QRIS payment, connection status, tickets, package upgrade)')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'portal:self_service'
WHERE r.slug = 'customer_portal'
ON CONFLICT DO NOTHING;

-- 3. Customer-initiated VA / QRIS payment intents (strictly scoped by customer_id + invoice_id)
CREATE TABLE IF NOT EXISTS portal_payment_intents (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE RESTRICT,
    invoice_id UUID NOT NULL REFERENCES invoices(id) ON DELETE RESTRICT,
    channel VARCHAR(32) NOT NULL
        CHECK (channel IN ('va_bca', 'va_mandiri', 'va_bni', 'va_bri', 'qris')),
    payment_code VARCHAR(128) NOT NULL,
    qris_payload TEXT,
    amount_due NUMERIC(18, 4) NOT NULL CHECK (amount_due > 0),
    instructions TEXT NOT NULL,
    status VARCHAR(24) NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'settled', 'expired', 'cancelled')),
    expires_at TIMESTAMPTZ NOT NULL,
    request_id VARCHAR(128) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_portal_payment_intents_customer_invoice
    ON portal_payment_intents (customer_id, invoice_id, created_at DESC);
