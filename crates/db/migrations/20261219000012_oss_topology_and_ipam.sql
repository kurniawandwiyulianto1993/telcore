-- OSS Network Topology (POP, BRAS, OLT, ODC, ODP) & IPAM (Native PostgreSQL INET/CIDR)
-- Issue #13 (PRD OSS-03, OSS-04)

CREATE TABLE network_pops (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    branch_id UUID NOT NULL REFERENCES branches(id) ON DELETE RESTRICT,
    code VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    address TEXT,
    latitude NUMERIC(9, 6),
    longitude NUMERIC(9, 6),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (latitude IS NULL AND longitude IS NULL)
        OR (latitude BETWEEN -90 AND 90 AND longitude BETWEEN -180 AND 180)
    )
);

CREATE INDEX idx_network_pops_branch_id ON network_pops (branch_id);

CREATE TABLE network_devices (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    pop_id UUID NOT NULL REFERENCES network_pops(id) ON DELETE RESTRICT,
    code VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    role VARCHAR(24) NOT NULL CHECK (role IN ('bras', 'olt', 'router', 'switch')),
    vendor VARCHAR(80) NOT NULL,
    model VARCHAR(120),
    management_ip INET NOT NULL UNIQUE,
    credential_secret_id UUID REFERENCES encrypted_secrets(id) ON DELETE RESTRICT,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_network_devices_pop_id ON network_devices (pop_id);
CREATE INDEX idx_network_devices_role ON network_devices (role);

CREATE TABLE olt_pon_ports (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    olt_device_id UUID NOT NULL REFERENCES network_devices(id) ON DELETE RESTRICT,
    slot_number SMALLINT NOT NULL CHECK (slot_number >= 0),
    port_number SMALLINT NOT NULL CHECK (port_number >= 0),
    label VARCHAR(64) NOT NULL,
    max_onts INTEGER NOT NULL DEFAULT 128 CHECK (max_onts > 0),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (olt_device_id, slot_number, port_number)
);

CREATE INDEX idx_olt_pon_ports_olt_device_id ON olt_pon_ports (olt_device_id);

CREATE TABLE odc_cabinets (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    pop_id UUID NOT NULL REFERENCES network_pops(id) ON DELETE RESTRICT,
    olt_pon_port_id UUID REFERENCES olt_pon_ports(id) ON DELETE RESTRICT,
    code VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    splitter_ratio VARCHAR(16) NOT NULL DEFAULT '1:4',
    port_capacity INTEGER NOT NULL DEFAULT 4 CHECK (port_capacity > 0),
    latitude NUMERIC(9, 6),
    longitude NUMERIC(9, 6),
    address TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (latitude IS NULL AND longitude IS NULL)
        OR (latitude BETWEEN -90 AND 90 AND longitude BETWEEN -180 AND 180)
    )
);

CREATE INDEX idx_odc_cabinets_pop_id ON odc_cabinets (pop_id);
CREATE INDEX idx_odc_cabinets_olt_pon_port_id ON odc_cabinets (olt_pon_port_id);

CREATE TABLE odp_boxes (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    odc_id UUID NOT NULL REFERENCES odc_cabinets(id) ON DELETE RESTRICT,
    code VARCHAR(64) NOT NULL UNIQUE,
    name VARCHAR(160) NOT NULL,
    splitter_ratio VARCHAR(16) NOT NULL DEFAULT '1:8',
    port_capacity INTEGER NOT NULL CHECK (port_capacity > 0),
    latitude NUMERIC(9, 6),
    longitude NUMERIC(9, 6),
    address TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (latitude IS NULL AND longitude IS NULL)
        OR (latitude BETWEEN -90 AND 90 AND longitude BETWEEN -180 AND 180)
    )
);

CREATE INDEX idx_odp_boxes_odc_id ON odp_boxes (odc_id);

CREATE TABLE subscription_odp_assignments (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    odp_id UUID NOT NULL REFERENCES odp_boxes(id) ON DELETE RESTRICT,
    port_number INTEGER NOT NULL CHECK (port_number >= 1),
    onu_serial VARCHAR(64),
    status VARCHAR(16) NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'released')),
    assigned_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    released_at TIMESTAMPTZ
);

-- DB-level anti-race condition: one active service per ODP port, and one active ODP port per subscription
CREATE UNIQUE INDEX uq_odp_active_port
    ON subscription_odp_assignments (odp_id, port_number)
    WHERE status = 'active';

CREATE UNIQUE INDEX uq_subscription_active_odp
    ON subscription_odp_assignments (subscription_id)
    WHERE status = 'active';

CREATE OR REPLACE FUNCTION fn_validate_odp_port_capacity()
RETURNS TRIGGER AS $$
DECLARE
    v_capacity INTEGER;
BEGIN
    SELECT port_capacity INTO v_capacity
    FROM odp_boxes
    WHERE id = NEW.odp_id;

    IF v_capacity IS NULL THEN
        RAISE EXCEPTION 'ODP box % does not exist', NEW.odp_id
            USING ERRCODE = 'foreign_key_violation';
    END IF;

    IF NEW.port_number > v_capacity THEN
        RAISE EXCEPTION 'ODP port % exceeds capacity %', NEW.port_number, v_capacity
            USING ERRCODE = 'check_violation';
    END IF;

    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_validate_odp_port_capacity
    BEFORE INSERT OR UPDATE OF odp_id, port_number ON subscription_odp_assignments
    FOR EACH ROW
    EXECUTE FUNCTION fn_validate_odp_port_capacity();

CREATE TABLE ipam_prefixes (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    branch_id UUID NOT NULL REFERENCES branches(id) ON DELETE RESTRICT,
    pop_id UUID REFERENCES network_pops(id) ON DELETE RESTRICT,
    parent_prefix_id UUID REFERENCES ipam_prefixes(id) ON DELETE RESTRICT,
    name VARCHAR(120) NOT NULL,
    prefix CIDR NOT NULL UNIQUE,
    ip_version SMALLINT NOT NULL CHECK (ip_version IN (4, 6)),
    purpose VARCHAR(24) NOT NULL CHECK (purpose IN ('container', 'dynamic_pool', 'static_ipv4', 'ipv6_pd')),
    pool_name VARCHAR(96),
    gateway INET,
    vlan_id INTEGER CHECK (vlan_id IS NULL OR (vlan_id BETWEEN 1 AND 4094)),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (family(prefix) = ip_version),
    CHECK (gateway IS NULL OR (family(gateway) = ip_version AND gateway <<= prefix))
);

CREATE INDEX idx_ipam_prefixes_branch_id ON ipam_prefixes (branch_id);
CREATE INDEX idx_ipam_prefixes_pop_id ON ipam_prefixes (pop_id);
CREATE INDEX idx_ipam_prefixes_parent_id ON ipam_prefixes (parent_prefix_id);
CREATE INDEX idx_ipam_prefixes_gist ON ipam_prefixes USING gist (prefix inet_ops);

CREATE OR REPLACE FUNCTION fn_validate_ipam_prefix_parent()
RETURNS TRIGGER AS $$
DECLARE
    v_parent_prefix CIDR;
    v_parent_version SMALLINT;
BEGIN
    IF NEW.parent_prefix_id IS NOT NULL THEN
        SELECT prefix, ip_version INTO v_parent_prefix, v_parent_version
        FROM ipam_prefixes
        WHERE id = NEW.parent_prefix_id;

        IF v_parent_prefix IS NULL THEN
            RAISE EXCEPTION 'Parent IPAM prefix % not found', NEW.parent_prefix_id
                USING ERRCODE = 'foreign_key_violation';
        END IF;

        IF NEW.ip_version <> v_parent_version OR NOT (NEW.prefix <<= v_parent_prefix) THEN
            RAISE EXCEPTION 'Prefix % is not contained within parent prefix %', NEW.prefix, v_parent_prefix
                USING ERRCODE = 'check_violation';
        END IF;
    END IF;

    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_validate_ipam_prefix_parent
    BEFORE INSERT OR UPDATE OF parent_prefix_id, prefix, ip_version ON ipam_prefixes
    FOR EACH ROW
    EXECUTE FUNCTION fn_validate_ipam_prefix_parent();

CREATE TABLE ipam_allocations (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    prefix_id UUID NOT NULL REFERENCES ipam_prefixes(id) ON DELETE RESTRICT,
    subscription_id UUID NOT NULL REFERENCES subscriptions(id) ON DELETE RESTRICT,
    allocated_cidr CIDR NOT NULL,
    allocation_kind VARCHAR(24) NOT NULL CHECK (allocation_kind IN ('static_ipv4', 'ipv6_pd', 'dynamic_lease')),
    status VARCHAR(16) NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'released')),
    allocated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    released_at TIMESTAMPTZ,
    -- DB-level anti-race condition: atomically rejects duplicate or overlapping active IPv4/IPv6 CIDR allocations
    CONSTRAINT ex_ipam_active_cidr_overlap
        EXCLUDE USING gist (allocated_cidr inet_ops WITH &&)
        WHERE (status = 'active')
);

CREATE INDEX idx_ipam_allocations_prefix_id ON ipam_allocations (prefix_id);
CREATE INDEX idx_ipam_allocations_subscription_id ON ipam_allocations (subscription_id);

CREATE OR REPLACE FUNCTION fn_validate_ipam_allocation_containment()
RETURNS TRIGGER AS $$
DECLARE
    v_prefix CIDR;
    v_version SMALLINT;
BEGIN
    SELECT prefix, ip_version INTO v_prefix, v_version
    FROM ipam_prefixes
    WHERE id = NEW.prefix_id;

    IF v_prefix IS NULL THEN
        RAISE EXCEPTION 'IPAM prefix % not found', NEW.prefix_id
            USING ERRCODE = 'foreign_key_violation';
    END IF;

    IF family(NEW.allocated_cidr) <> v_version OR NOT (NEW.allocated_cidr <<= v_prefix) THEN
        RAISE EXCEPTION 'Allocated CIDR % is outside parent prefix %', NEW.allocated_cidr, v_prefix
            USING ERRCODE = 'check_violation';
    END IF;

    IF NEW.allocation_kind = 'static_ipv4' AND family(NEW.allocated_cidr) <> 4 THEN
        RAISE EXCEPTION 'static_ipv4 allocation requires IPv4 CIDR'
            USING ERRCODE = 'check_violation';
    END IF;

    IF NEW.allocation_kind = 'ipv6_pd' AND family(NEW.allocated_cidr) <> 6 THEN
        RAISE EXCEPTION 'ipv6_pd allocation requires IPv6 CIDR'
            USING ERRCODE = 'check_violation';
    END IF;

    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_validate_ipam_allocation_containment
    BEFORE INSERT OR UPDATE OF prefix_id, allocated_cidr, allocation_kind ON ipam_allocations
    FOR EACH ROW
    EXECUTE FUNCTION fn_validate_ipam_allocation_containment();

-- RBAC Permissions for Network Topology & IPAM
INSERT INTO permissions (code, description) VALUES
    ('network:read', 'View network topology inventory (POP, BRAS, OLT, ODC, ODP)'),
    ('network:write', 'Create and manage network topology inventory and ODP port assignments'),
    ('ipam:read', 'View IPAM prefixes, dynamic pools, and static IP/IPv6 PD allocations'),
    ('ipam:write', 'Create IPAM prefixes/pools and allocate or release IP/IPv6 PD prefixes')
ON CONFLICT (code) DO NOTHING;

-- Grant network & IPAM read/write to super_admin and noc_engineer
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN ('network:read', 'network:write', 'ipam:read', 'ipam:write')
WHERE r.slug IN ('super_admin', 'noc_engineer')
ON CONFLICT DO NOTHING;

-- Grant read-only network & IPAM permissions to field_technician and auditor
INSERT INTO role_permissions (role_id, permission_id)
SELECT r.id, p.id
FROM roles r
JOIN permissions p ON p.code IN ('network:read', 'ipam:read')
WHERE r.slug IN ('field_technician', 'auditor')
ON CONFLICT DO NOTHING;
