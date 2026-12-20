-- Issue #23 (PRD PLT-07): 2FA (TOTP + Encrypted Recovery Codes) & Enterprise SSO (OIDC / Google Workspace)

CREATE TABLE IF NOT EXISTS user_mfa_totp (
    user_id UUID PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    secret_ciphertext BYTEA NOT NULL,
    secret_nonce BYTEA NOT NULL,
    is_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    enrolled_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    verified_at TIMESTAMPTZ,
    last_used_step BIGINT,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_totp_nonce_len CHECK (octet_length(secret_nonce) = 12)
);

CREATE TABLE IF NOT EXISTS user_mfa_recovery_codes (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    code_hash VARCHAR(64) NOT NULL,
    code_ciphertext BYTEA NOT NULL,
    code_nonce BYTEA NOT NULL,
    used_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (user_id, code_hash),
    CONSTRAINT chk_recovery_nonce_len CHECK (octet_length(code_nonce) = 12)
);

CREATE INDEX IF NOT EXISTS idx_user_mfa_recovery_unused
    ON user_mfa_recovery_codes (user_id, code_hash)
    WHERE used_at IS NULL;

CREATE TABLE IF NOT EXISTS oidc_providers (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    provider_slug VARCHAR(64) NOT NULL UNIQUE,
    display_name VARCHAR(160) NOT NULL,
    issuer TEXT NOT NULL,
    client_id VARCHAR(255) NOT NULL,
    hosted_domain VARCHAR(255),
    signing_alg VARCHAR(16) NOT NULL DEFAULT 'HS256' CHECK (signing_alg IN ('HS256', 'RS256')),
    verification_key_ciphertext BYTEA NOT NULL,
    verification_key_nonce BYTEA NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT chk_oidc_key_nonce_len CHECK (octet_length(verification_key_nonce) = 12)
);

CREATE TABLE IF NOT EXISTS oidc_role_mappings (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    provider_id UUID NOT NULL REFERENCES oidc_providers(id) ON DELETE CASCADE,
    match_type VARCHAR(16) NOT NULL CHECK (match_type IN ('email', 'group', 'domain')),
    match_value VARCHAR(255) NOT NULL,
    role_slug VARCHAR(64) NOT NULL REFERENCES roles(slug) ON DELETE RESTRICT,
    branch_id UUID REFERENCES branches(id) ON DELETE RESTRICT,
    all_branches BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (provider_id, match_type, match_value, role_slug)
);

CREATE TABLE IF NOT EXISTS user_oidc_identities (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    provider_id UUID NOT NULL REFERENCES oidc_providers(id) ON DELETE CASCADE,
    oidc_subject VARCHAR(255) NOT NULL,
    email VARCHAR(255) NOT NULL,
    last_login_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (provider_id, oidc_subject)
);

-- RBAC permission for managing enterprise OIDC SSO providers & role mappings
INSERT INTO permissions (code, description)
VALUES ('auth:sso_manage', 'Manage OIDC / Google Workspace SSO providers and role mappings')
ON CONFLICT (code) DO NOTHING;

INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code = 'auth:sso_manage'
WHERE r.slug = 'super_admin'
ON CONFLICT DO NOTHING;
