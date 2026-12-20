-- Issue #67 (MNT-05): Lookup table journal_reference_types replacing repeated
-- DROP/ADD modifications of journal_entries_reference_type_check.

CREATE TABLE IF NOT EXISTS journal_reference_types (
    code VARCHAR(48) PRIMARY KEY,
    description TEXT NOT NULL
);

INSERT INTO journal_reference_types (code, description) VALUES
    ('invoice_issued', 'Customer invoice issued and accounts receivable recognized'),
    ('payment_received', 'Customer payment settled against accounts receivable'),
    ('deposit_applied', 'Customer overpayment deposit applied to an invoice'),
    ('credit_note_approved', 'Approved credit note or SLA restitution adjustment'),
    ('debit_note_approved', 'Approved debit note adjustment'),
    ('deferred_revenue_recognition', 'Periodic recognition of deferred subscription revenue'),
    ('inventory_inbound', 'Inventory goods receipt into warehouse'),
    ('inventory_consumed', 'Consumable or CPE stock issued for field installation/maintenance'),
    ('inventory_scrap', 'Damaged or obsolete inventory written off as scrap'),
    ('inventory_returned', 'Inventory or CPE returned back to warehouse'),
    ('cpe_replacement_penalty', 'Penalty billed for unreturned or damaged company-owned CPE'),
    ('inventory_opname_adjustment', 'Stock opname variance adjustment journal'),
    ('manual_journal', 'Manual general ledger journal entry'),
    ('ap_bill_recorded', 'Accounts payable vendor bill recorded'),
    ('ap_bill_paid', 'Accounts payable vendor bill paid'),
    ('fixed_asset_acquired', 'Fixed asset acquisition capitalized'),
    ('fixed_asset_depreciation', 'Monthly straight-line fixed asset depreciation charge')
ON CONFLICT (code) DO NOTHING;

ALTER TABLE journal_entries
    DROP CONSTRAINT IF EXISTS journal_entries_reference_type_check;

ALTER TABLE journal_entries
    DROP CONSTRAINT IF EXISTS journal_entries_reference_type_fkey;

ALTER TABLE journal_entries
    ADD CONSTRAINT journal_entries_reference_type_fkey
    FOREIGN KEY (reference_type)
    REFERENCES journal_reference_types (code)
    ON DELETE RESTRICT;
