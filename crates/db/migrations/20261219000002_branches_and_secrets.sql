-- Multi-branch / area / POP master table (PLT-04) and Encrypted Secret Store (PLT-05).

CREATE TABLE IF NOT EXISTS branches (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    code VARCHAR(32) NOT NULL UNIQUE,
    name VARCHAR(120) NOT NULL,
    region VARCHAR(120),
    address TEXT,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_branches_is_active ON branches (is_active);

CREATE TABLE IF NOT EXISTS encrypted_secrets (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    branch_id UUID REFERENCES branches(id) ON DELETE RESTRICT,
    name VARCHAR(120) NOT NULL,
    kind VARCHAR(64) NOT NULL,
    ciphertext BYTEA NOT NULL,
    nonce BYTEA NOT NULL CHECK (octet_length(nonce) = 12),
    key_version SMALLINT NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT uq_encrypted_secrets_branch_name UNIQUE (branch_id, name)
);

CREATE UNIQUE INDEX IF NOT EXISTS uq_encrypted_secrets_global_name
    ON encrypted_secrets (name)
    WHERE branch_id IS NULL;

CREATE INDEX IF NOT EXISTS idx_encrypted_secrets_branch_id
    ON encrypted_secrets (branch_id);
