-- Isolated FreeRADIUS Operational Database Schema (radcheck, radreply, radusergroup, radacct)
-- Runs on a dedicated RADIUS PostgreSQL database/instance isolated from the ERP database
-- so high-frequency radacct writes never impact ERP transactions and ERP downtime never disrupts AAA.

CREATE TABLE IF NOT EXISTS radcheck (
    id BIGSERIAL PRIMARY KEY,
    username VARCHAR(64) NOT NULL,
    attribute VARCHAR(64) NOT NULL,
    op CHAR(2) NOT NULL DEFAULT ':=',
    value VARCHAR(253) NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_radcheck_username ON radcheck (username);

CREATE TABLE IF NOT EXISTS radreply (
    id BIGSERIAL PRIMARY KEY,
    username VARCHAR(64) NOT NULL,
    attribute VARCHAR(64) NOT NULL,
    op CHAR(2) NOT NULL DEFAULT ':=',
    value VARCHAR(253) NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_radreply_username ON radreply (username);

CREATE TABLE IF NOT EXISTS radusergroup (
    id BIGSERIAL PRIMARY KEY,
    username VARCHAR(64) NOT NULL,
    groupname VARCHAR(64) NOT NULL,
    priority INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS idx_radusergroup_username ON radusergroup (username);

CREATE TABLE IF NOT EXISTS radacct (
    radacctid BIGSERIAL PRIMARY KEY,
    acctsessionid VARCHAR(64) NOT NULL,
    acctuniqueid VARCHAR(32) NOT NULL UNIQUE,
    username VARCHAR(64) NOT NULL,
    nasipaddress INET NOT NULL,
    nasportid VARCHAR(32),
    acctstarttime TIMESTAMPTZ,
    acctupdatetime TIMESTAMPTZ,
    acctstoptime TIMESTAMPTZ,
    acctsessiontime BIGINT NOT NULL DEFAULT 0,
    acctinputoctets BIGINT NOT NULL DEFAULT 0,
    acctoutputoctets BIGINT NOT NULL DEFAULT 0,
    framedipaddress INET,
    framedipv6prefix CIDR,
    callingstationid VARCHAR(50),
    acctterminatecause VARCHAR(32)
);

CREATE INDEX IF NOT EXISTS idx_radacct_username_starttime
    ON radacct (username, acctstarttime DESC);

CREATE INDEX IF NOT EXISTS idx_radacct_active_sessions
    ON radacct (username)
    WHERE acctstoptime IS NULL;
