-- Sequential Gapless Invoice Numbering, PDF Storage Metadata & Notification Logs (BIL-02).

ALTER TABLE invoices
    ADD COLUMN IF NOT EXISTS branch_id UUID REFERENCES branches(id) ON DELETE RESTRICT,
    ADD COLUMN IF NOT EXISTS pdf_storage_key TEXT,
    ADD COLUMN IF NOT EXISTS pdf_generated_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS idx_invoices_branch_period
    ON invoices (branch_id, issue_date DESC);

CREATE TABLE IF NOT EXISTS invoice_sequences (
    branch_id UUID NOT NULL REFERENCES branches(id) ON DELETE RESTRICT,
    period_ym CHAR(6) NOT NULL CHECK (period_ym ~ '^[0-9]{6}$'),
    last_seq BIGINT NOT NULL DEFAULT 0 CHECK (last_seq >= 0),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (branch_id, period_ym)
);

CREATE TABLE IF NOT EXISTS invoice_notifications (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    invoice_id UUID NOT NULL REFERENCES invoices(id) ON DELETE RESTRICT,
    channel VARCHAR(24) NOT NULL CHECK (channel IN ('email', 'whatsapp')),
    recipient VARCHAR(255) NOT NULL,
    idempotency_key VARCHAR(160) NOT NULL UNIQUE,
    status VARCHAR(24) NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'retrying', 'sent', 'failed')),
    attempt_count INT NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    max_attempts INT NOT NULL DEFAULT 5 CHECK (max_attempts > 0),
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    provider_message_id VARCHAR(255),
    last_error TEXT,
    sent_at TIMESTAMPTZ,
    trace_id VARCHAR(128) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_invoice_notifications_due
    ON invoice_notifications (next_attempt_at ASC)
    WHERE status IN ('pending', 'retrying');

CREATE INDEX IF NOT EXISTS idx_invoice_notifications_invoice_id
    ON invoice_notifications (invoice_id, channel);
