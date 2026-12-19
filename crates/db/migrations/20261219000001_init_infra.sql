-- Initial infrastructure foundation for Telcore.
-- Ensures pgcrypto extension and standardized NUMERIC(18,4) monetary domain.

CREATE EXTENSION IF NOT EXISTS pgcrypto;

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_type WHERE typname = 'telcore_money') THEN
        CREATE DOMAIN telcore_money AS NUMERIC(18,4);
    END IF;
END
$$;
