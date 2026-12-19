-- Issue #22 (PRD ACC-03): Executive Analytics & ISP KPI Dashboard
-- Performance indexes for p95 < 200ms dashboard aggregation + RBAC analytics:read

CREATE INDEX IF NOT EXISTS idx_subscriptions_status_location_pkg
    ON subscriptions (status, service_location_id, package_id);

CREATE INDEX IF NOT EXISTS idx_sub_status_history_to_status_effective
    ON subscription_status_history (to_status, effective_date DESC, subscription_id);

CREATE INDEX IF NOT EXISTS idx_invoices_issue_date_branch_nonvoid
    ON invoices (issue_date DESC, branch_id, customer_id)
    WHERE status <> 'void';

CREATE INDEX IF NOT EXISTS idx_payments_settled_invoice
    ON payments (invoice_id, created_at DESC)
    WHERE status = 'settled';

CREATE INDEX IF NOT EXISTS idx_tickets_created_branch_noncancelled
    ON tickets (created_at DESC, branch_id, customer_id)
    WHERE status <> 'cancelled';

CREATE INDEX IF NOT EXISTS idx_customers_type_id
    ON customers (customer_type, id);

-- Seed RBAC permission for Executive Analytics Dashboard
INSERT INTO permissions (code, description)
VALUES ('analytics:read', 'View executive analytics and ISP KPI dashboards')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'analytics:read'
WHERE r.slug IN (
    'super_admin',
    'finance_billing',
    'finance_manager',
    'noc_engineer',
    'sales_cs',
    'auditor'
)
ON CONFLICT DO NOTHING;
