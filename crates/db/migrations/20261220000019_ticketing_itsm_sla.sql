-- ITSM/ITIL Ticketing Engine: Incident vs Service Request, Impact x Urgency Priority Matrix, SLA Calendar/Pause/Escalation & Public/Internal Collaboration (TKT-01, TKT-02, TKT-03, TKT-04).

-- 1. SLA Policies & Operational Holidays
CREATE TABLE IF NOT EXISTS sla_policies (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    sla_tier VARCHAR(32) NOT NULL DEFAULT 'standard',
    priority VARCHAR(8) NOT NULL CHECK (priority IN ('p1', 'p2', 'p3', 'p4')),
    calendar_mode VARCHAR(24) NOT NULL DEFAULT '24x7'
        CHECK (calendar_mode IN ('24x7', 'business_hours')),
    response_target_minutes INT NOT NULL CHECK (response_target_minutes > 0),
    resolution_target_minutes INT NOT NULL CHECK (resolution_target_minutes > 0),
    tz_offset_minutes INT NOT NULL DEFAULT 420,
    work_start_hour INT NOT NULL DEFAULT 8 CHECK (work_start_hour >= 0 AND work_start_hour <= 23),
    work_end_hour INT NOT NULL DEFAULT 17 CHECK (work_end_hour >= 1 AND work_end_hour <= 24),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (work_end_hour > work_start_hour)
);

CREATE TABLE IF NOT EXISTS sla_holidays (
    holiday_date DATE PRIMARY KEY,
    description TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Seed default SLA policies for P1-P4
INSERT INTO sla_policies (code, name, sla_tier, priority, calendar_mode, response_target_minutes, resolution_target_minutes) VALUES
    ('STD-P1-24X7', 'Standard P1 Critical (24/7)', 'standard', 'p1', '24x7', 15, 240),
    ('STD-P2-24X7', 'Standard P2 High (24/7)', 'standard', 'p2', '24x7', 30, 480),
    ('STD-P3-BH', 'Standard P3 Medium (Business Hours)', 'standard', 'p3', 'business_hours', 60, 1080),
    ('STD-P4-BH', 'Standard P4 Low (Business Hours)', 'standard', 'p4', 'business_hours', 120, 2160)
ON CONFLICT (code) DO NOTHING;

-- 2. ITSM Tickets (Strict Separation: Incident vs Service Request)
CREATE TABLE IF NOT EXISTS tickets (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    ticket_number VARCHAR(64) NOT NULL UNIQUE,
    ticket_type VARCHAR(24) NOT NULL CHECK (ticket_type IN ('incident', 'service_request')),
    category VARCHAR(48) NOT NULL,
    subject VARCHAR(200) NOT NULL,
    description TEXT NOT NULL,
    status VARCHAR(24) NOT NULL DEFAULT 'new'
        CHECK (status IN ('new', 'assigned', 'in_progress', 'pending_customer', 'resolved', 'closed', 'cancelled')),
    impact VARCHAR(16) NOT NULL CHECK (impact IN ('high', 'medium', 'low')),
    urgency VARCHAR(16) NOT NULL CHECK (urgency IN ('high', 'medium', 'low')),
    priority VARCHAR(8) NOT NULL CHECK (priority IN ('p1', 'p2', 'p3', 'p4')),
    branch_id UUID REFERENCES branches(id) ON DELETE RESTRICT,
    customer_id UUID REFERENCES customers(id) ON DELETE RESTRICT,
    subscription_id UUID REFERENCES subscriptions(id) ON DELETE RESTRICT,
    serialized_device_id UUID REFERENCES serialized_devices(id) ON DELETE RESTRICT,
    sla_policy_id UUID REFERENCES sla_policies(id) ON DELETE RESTRICT,
    calendar_mode VARCHAR(24) NOT NULL DEFAULT '24x7'
        CHECK (calendar_mode IN ('24x7', 'business_hours')),
    response_target_minutes INT NOT NULL CHECK (response_target_minutes > 0),
    resolution_target_minutes INT NOT NULL CHECK (resolution_target_minutes > 0),
    tz_offset_minutes INT NOT NULL DEFAULT 420,
    work_start_hour INT NOT NULL DEFAULT 8,
    work_end_hour INT NOT NULL DEFAULT 17,
    first_response_at TIMESTAMPTZ,
    resolved_at TIMESTAMPTZ,
    closed_at TIMESTAMPTZ,
    escalation_75_notified_at TIMESTAMPTZ,
    escalation_90_notified_at TIMESTAMPTZ,
    assigned_to UUID REFERENCES users(id) ON DELETE SET NULL,
    created_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_tickets_type_status_priority
    ON tickets (ticket_type, status, priority, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_tickets_subscription
    ON tickets (subscription_id)
    WHERE subscription_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_tickets_device
    ON tickets (serialized_device_id)
    WHERE serialized_device_id IS NOT NULL;

-- 3. SLA Pause Intervals (Pending Customer)
CREATE TABLE IF NOT EXISTS ticket_sla_pauses (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    ticket_id UUID NOT NULL REFERENCES tickets(id) ON DELETE CASCADE,
    paused_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resumed_at TIMESTAMPTZ,
    reason TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_ticket_sla_pauses_ticket
    ON ticket_sla_pauses (ticket_id, paused_at ASC);

-- 4. Ticket Comments (Public vs Internal Notes)
CREATE TABLE IF NOT EXISTS ticket_comments (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    ticket_id UUID NOT NULL REFERENCES tickets(id) ON DELETE CASCADE,
    visibility VARCHAR(16) NOT NULL CHECK (visibility IN ('public', 'internal')),
    body TEXT NOT NULL,
    author_id UUID REFERENCES users(id) ON DELETE SET NULL,
    customer_notified BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_ticket_comments_ticket
    ON ticket_comments (ticket_id, created_at ASC);

-- 5. Ticket Attachments
CREATE TABLE IF NOT EXISTS ticket_attachments (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    ticket_id UUID NOT NULL REFERENCES tickets(id) ON DELETE CASCADE,
    comment_id UUID REFERENCES ticket_comments(id) ON DELETE SET NULL,
    file_name VARCHAR(255) NOT NULL,
    content_type VARCHAR(128) NOT NULL,
    storage_key TEXT NOT NULL,
    size_bytes BIGINT NOT NULL CHECK (size_bytes >= 0),
    uploaded_by UUID REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_ticket_attachments_ticket
    ON ticket_attachments (ticket_id, created_at ASC);

-- 6. RBAC Permissions for Ticketing
INSERT INTO permissions (code, description) VALUES
    ('ticketing:read', 'Read ITSM tickets, SLA clocks, comments, and attachments'),
    ('ticketing:write', 'Create, transition, comment, attach files, and configure SLA policies for tickets')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'ticketing:write'
WHERE r.slug IN ('super_admin', 'noc_engineer', 'sales_cs', 'field_technician')
ON CONFLICT DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'ticketing:read'
WHERE r.slug IN ('super_admin', 'noc_engineer', 'sales_cs', 'field_technician', 'warehouse_procurement', 'auditor')
ON CONFLICT DO NOTHING;
