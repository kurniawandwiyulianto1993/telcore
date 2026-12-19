-- Authentication, Sessions (JWT + Refresh Token Rotation), and Granular RBAC (PLT-01, PLT-02).

CREATE TABLE IF NOT EXISTS roles (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    slug VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(120) NOT NULL,
    is_read_only BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS permissions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(96) NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS role_permissions (
    role_id UUID NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    permission_id UUID NOT NULL REFERENCES permissions(id) ON DELETE CASCADE,
    PRIMARY KEY (role_id, permission_id)
);

CREATE TABLE IF NOT EXISTS users (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    username VARCHAR(64) NOT NULL UNIQUE,
    email VARCHAR(160) NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    full_name VARCHAR(160) NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    all_branches BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS user_roles (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id UUID NOT NULL REFERENCES roles(id) ON DELETE RESTRICT,
    PRIMARY KEY (user_id, role_id)
);

CREATE TABLE IF NOT EXISTS user_branches (
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    branch_id UUID NOT NULL REFERENCES branches(id) ON DELETE RESTRICT,
    PRIMARY KEY (user_id, branch_id)
);

CREATE TABLE IF NOT EXISTS auth_sessions (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    family_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_at TIMESTAMPTZ,
    revoke_reason TEXT,
    ip_address TEXT,
    user_agent TEXT
);

CREATE INDEX IF NOT EXISTS idx_auth_sessions_user_id ON auth_sessions (user_id);
CREATE INDEX IF NOT EXISTS idx_auth_sessions_family_id ON auth_sessions (family_id);

CREATE TABLE IF NOT EXISTS refresh_tokens (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    session_id UUID NOT NULL REFERENCES auth_sessions(id) ON DELETE CASCADE,
    family_id UUID NOT NULL,
    token_hash VARCHAR(64) NOT NULL UNIQUE,
    expires_at TIMESTAMPTZ NOT NULL,
    used_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    replaced_by UUID REFERENCES refresh_tokens(id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_refresh_tokens_family_id ON refresh_tokens (family_id);
CREATE INDEX IF NOT EXISTS idx_refresh_tokens_session_id ON refresh_tokens (session_id);

-- Seed 7 built-in PRD roles
INSERT INTO roles (slug, name, is_read_only) VALUES
    ('super_admin', 'Super Admin', FALSE),
    ('sales_cs', 'Sales & CS', FALSE),
    ('finance_billing', 'Finance & Billing', FALSE),
    ('noc_engineer', 'NOC & Network Engineer', FALSE),
    ('field_technician', 'Teknisi Lapangan', FALSE),
    ('warehouse_procurement', 'Warehouse & Procurement', FALSE),
    ('auditor', 'Auditor', TRUE)
ON CONFLICT (slug) DO NOTHING;

-- Seed granular resource:action permissions
INSERT INTO permissions (code, description) VALUES
    ('branch:read', 'Read branch/area/POP records'),
    ('branch:write', 'Create, update, activate, deactivate, or delete branches'),
    ('secret:read', 'Read secret metadata'),
    ('secret:write', 'Create or rotate encrypted secrets'),
    ('user:read', 'Read user profiles and role assignments'),
    ('user:manage', 'Create or update users and RBAC roles'),
    ('session:revoke', 'Force logout / revoke active user sessions'),
    ('audit:read', 'Read immutable audit logs'),
    ('lead:read', 'Read CRM leads'),
    ('lead:write', 'Create or update CRM leads'),
    ('customer:read', 'Read customer and subscription data'),
    ('customer:write', 'Create or update customer and subscription data'),
    ('package:read', 'Read service package catalog'),
    ('package:write', 'Manage service package catalog'),
    ('invoice:read', 'Read invoices and billing statements'),
    ('invoice:write', 'Issue invoices and credit/debit notes'),
    ('invoice:void', 'Void or adjust invoices via credit note'),
    ('payment:read', 'Read payment transactions'),
    ('payment:verify', 'Verify manual payments and reconcile AR'),
    ('tax:export', 'Export tax/Coretax reports'),
    ('network:read', 'Read network topology, OLT, BRAS, and RADIUS state'),
    ('network:write', 'Configure network devices and RADIUS profiles'),
    ('network:coa_execute', 'Execute RADIUS CoA / Disconnect commands'),
    ('ipam:read', 'Read IPAM pools and allocations'),
    ('ipam:write', 'Manage IPAM pools and allocations'),
    ('ticket:read', 'Read support/incident tickets'),
    ('ticket:write', 'Create, assign, or resolve tickets'),
    ('work_order:read', 'Read assigned field work orders'),
    ('work_order:write', 'Update and close assigned field work orders'),
    ('inventory:read', 'Read warehouse inventory'),
    ('inventory:write', 'Manage warehouse stock movements'),
    ('cpe:read', 'Read CPE inventory and serial numbers'),
    ('cpe:scan', 'Scan and attach CPE during field installation'),
    ('cpe:transfer', 'Transfer CPE between warehouses and technicians'),
    ('procurement:read', 'Read purchase requisitions and orders'),
    ('procurement:write', 'Create and manage purchase requisitions and orders'),
    ('report:read', 'Read financial and operational KPI reports')
ON CONFLICT (code) DO NOTHING;

-- Map permissions to roles
-- 1. Super Admin: all permissions (audit logs remain append-only; no audit:write exists)
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
CROSS JOIN permissions p
WHERE r.slug = 'super_admin'
ON CONFLICT DO NOTHING;

-- 2. Sales & CS
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN (
    'branch:read', 'lead:read', 'lead:write', 'customer:read', 'customer:write',
    'package:read', 'ticket:read', 'ticket:write'
)
WHERE r.slug = 'sales_cs'
ON CONFLICT DO NOTHING;

-- 3. Finance & Billing
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN (
    'branch:read', 'customer:read', 'package:read',
    'invoice:read', 'invoice:write', 'invoice:void',
    'payment:read', 'payment:verify', 'tax:export', 'report:read'
)
WHERE r.slug = 'finance_billing'
ON CONFLICT DO NOTHING;

-- 4. NOC & Network Engineer
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN (
    'branch:read', 'customer:read', 'network:read', 'network:write',
    'network:coa_execute', 'ipam:read', 'ipam:write', 'ticket:read', 'ticket:write'
)
WHERE r.slug = 'noc_engineer'
ON CONFLICT DO NOTHING;

-- 5. Teknisi Lapangan
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN (
    'branch:read', 'work_order:read', 'work_order:write',
    'cpe:read', 'cpe:scan', 'ticket:read', 'ticket:write'
)
WHERE r.slug = 'field_technician'
ON CONFLICT DO NOTHING;

-- 6. Warehouse & Procurement
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN (
    'branch:read', 'inventory:read', 'inventory:write',
    'cpe:read', 'cpe:transfer', 'procurement:read', 'procurement:write'
)
WHERE r.slug = 'warehouse_procurement'
ON CONFLICT DO NOTHING;

-- 7. Auditor (STRICTLY READ-ONLY — zero write/mutate permissions)
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN (
    'branch:read', 'secret:read', 'user:read', 'audit:read',
    'lead:read', 'customer:read', 'package:read', 'invoice:read',
    'payment:read', 'network:read', 'ipam:read', 'ticket:read',
    'work_order:read', 'inventory:read', 'cpe:read', 'procurement:read', 'report:read'
)
WHERE r.slug = 'auditor'
ON CONFLICT DO NOTHING;
