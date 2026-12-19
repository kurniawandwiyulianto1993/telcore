-- CRM Master Data Pelanggan: Residensial & Korporat, Multi-Service, Document Attachments (CRM-03).

CREATE TABLE IF NOT EXISTS customers (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    customer_code VARCHAR(32) NOT NULL UNIQUE,
    customer_type VARCHAR(24) NOT NULL
        CHECK (customer_type IN ('residential', 'corporate')),
    full_name VARCHAR(160) NOT NULL,
    company_name VARCHAR(160),
    nik VARCHAR(16),
    npwp VARCHAR(16),
    phone VARCHAR(32) NOT NULL,
    email VARCHAR(160),
    billing_address TEXT NOT NULL,
    technical_contact JSONB,
    finance_contact JSONB,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_customers_nik_unique
    ON customers (nik) WHERE nik IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_customers_npwp_unique
    ON customers (npwp) WHERE npwp IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_customers_phone ON customers (phone);
CREATE INDEX IF NOT EXISTS idx_customers_lower_name ON customers (LOWER(full_name));
CREATE INDEX IF NOT EXISTS idx_customers_lower_company
    ON customers (LOWER(company_name)) WHERE company_name IS NOT NULL;

CREATE TABLE IF NOT EXISTS customer_service_locations (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
    branch_id UUID NOT NULL REFERENCES branches(id) ON DELETE RESTRICT,
    site_label VARCHAR(120) NOT NULL,
    installation_address TEXT NOT NULL,
    site_contact JSONB,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_customer_service_locations_customer_id
    ON customer_service_locations (customer_id);
CREATE INDEX IF NOT EXISTS idx_customer_service_locations_branch_id
    ON customer_service_locations (branch_id);

CREATE TABLE IF NOT EXISTS customer_documents (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
    document_type VARCHAR(32) NOT NULL
        CHECK (document_type IN ('ktp', 'npwp', 'nib', 'contract', 'other')),
    file_name VARCHAR(255) NOT NULL,
    content_type VARCHAR(120) NOT NULL,
    storage_key TEXT NOT NULL UNIQUE,
    size_bytes BIGINT NOT NULL CHECK (size_bytes >= 0),
    uploaded_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_customer_documents_customer_id
    ON customer_documents (customer_id);
