use crate::BillingModel;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const COA_CASH_BANK: &str = "1110";
pub const COA_ACCOUNTS_RECEIVABLE: &str = "1120";
pub const COA_VAT_OUTPUT: &str = "2110";
pub const COA_CUSTOMER_DEPOSIT: &str = "2120";
pub const COA_DEFERRED_REVENUE: &str = "2130";
pub const COA_SERVICE_REVENUE: &str = "4110";
pub const COA_SALES_RETURNS: &str = "4120";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AccountingError {
    #[error("unbalanced journal entry: debit={debit}, credit={credit}")]
    UnbalancedJournal { debit: Decimal, credit: Decimal },
    #[error("invalid journal entry: {0}")]
    InvalidEntry(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalReferenceType {
    InvoiceIssued,
    PaymentReceived,
    DepositApplied,
    CreditNoteApproved,
    DebitNoteApproved,
    DeferredRevenueRecognition,
}

impl JournalReferenceType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InvoiceIssued => "invoice_issued",
            Self::PaymentReceived => "payment_received",
            Self::DepositApplied => "deposit_applied",
            Self::CreditNoteApproved => "credit_note_approved",
            Self::DebitNoteApproved => "debit_note_approved",
            Self::DeferredRevenueRecognition => "deferred_revenue_recognition",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalLineDraft {
    pub account_code: String,
    pub debit: Decimal,
    pub credit: Decimal,
    pub memo: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntryDraft {
    pub entry_date: NaiveDate,
    pub reference_type: JournalReferenceType,
    pub reference_id: Uuid,
    pub customer_id: Option<Uuid>,
    pub branch_id: Option<Uuid>,
    pub currency: String,
    pub description: String,
    pub idempotency_key: String,
    pub lines: Vec<JournalLineDraft>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgingBucket {
    Days0To30,
    Days31To60,
    Days61To90,
    Over90Days,
}

impl AgingBucket {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Days0To30 => "0-30",
            Self::Days31To60 => "31-60",
            Self::Days61To90 => "61-90",
            Self::Over90Days => ">90",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalExportRow {
    pub entry_number: String,
    pub entry_date: NaiveDate,
    pub reference_type: String,
    pub account_code: String,
    pub account_name: String,
    pub debit: Decimal,
    pub credit: Decimal,
    pub currency: String,
    pub memo: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvoiceExportRow {
    pub invoice_number: String,
    pub customer_code: String,
    pub customer_name: String,
    pub customer_segment: String,
    pub branch_code: String,
    pub issue_date: NaiveDate,
    pub due_date: NaiveDate,
    pub total_amount: Decimal,
    pub paid_amount: Decimal,
    pub status: String,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArAgingRow {
    pub invoice_id: Uuid,
    pub invoice_number: String,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub customer_segment: String,
    pub branch_id: Option<Uuid>,
    pub branch_code: Option<String>,
    pub sales_user_id: Option<Uuid>,
    pub due_date: NaiveDate,
    pub days_overdue: i64,
    pub bucket: AgingBucket,
    pub outstanding_amount: Decimal,
    pub currency: String,
}

pub fn validate_journal_draft(
    _draft: &JournalEntryDraft,
) -> Result<(Decimal, Decimal), AccountingError> {
    Err(AccountingError::InvalidEntry(
        "validate_journal_draft not implemented yet".to_string(),
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn build_invoice_issued_journal(
    _invoice_id: Uuid,
    _invoice_number: &str,
    _customer_id: Uuid,
    _branch_id: Option<Uuid>,
    _entry_date: NaiveDate,
    _billing_model: BillingModel,
    _base_amount: Decimal,
    _vat_amount: Decimal,
    _currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    Err(AccountingError::InvalidEntry(
        "build_invoice_issued_journal not implemented yet".to_string(),
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn build_payment_received_journal(
    _payment_id: Uuid,
    _invoice_number: &str,
    _customer_id: Uuid,
    _branch_id: Option<Uuid>,
    _entry_date: NaiveDate,
    _applied_amount: Decimal,
    _overpayment_amount: Decimal,
    _currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    Err(AccountingError::InvalidEntry(
        "build_payment_received_journal not implemented yet".to_string(),
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn build_deposit_applied_journal(
    _payment_id: Uuid,
    _invoice_number: &str,
    _customer_id: Uuid,
    _branch_id: Option<Uuid>,
    _entry_date: NaiveDate,
    _offset_amount: Decimal,
    _currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    Err(AccountingError::InvalidEntry(
        "build_deposit_applied_journal not implemented yet".to_string(),
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn build_credit_note_journal(
    _adjustment_id: Uuid,
    _note_number: &str,
    _customer_id: Uuid,
    _branch_id: Option<Uuid>,
    _entry_date: NaiveDate,
    _base_amount: Decimal,
    _vat_amount: Decimal,
    _currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    Err(AccountingError::InvalidEntry(
        "build_credit_note_journal not implemented yet".to_string(),
    ))
}

#[allow(clippy::too_many_arguments)]
pub fn build_debit_note_journal(
    _adjustment_id: Uuid,
    _note_number: &str,
    _customer_id: Uuid,
    _branch_id: Option<Uuid>,
    _entry_date: NaiveDate,
    _base_amount: Decimal,
    _vat_amount: Decimal,
    _currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    Err(AccountingError::InvalidEntry(
        "build_debit_note_journal not implemented yet".to_string(),
    ))
}

pub fn classify_aging_bucket(_due_date: NaiveDate, _as_of_date: NaiveDate) -> (i64, AgingBucket) {
    unimplemented!("classify_aging_bucket not implemented yet")
}

pub fn export_journals_csv(_rows: &[JournalExportRow]) -> String {
    unimplemented!("export_journals_csv not implemented yet")
}

pub fn export_ar_aging_csv(_rows: &[ArAgingRow]) -> String {
    unimplemented!("export_ar_aging_csv not implemented yet")
}

pub fn export_accounting_xlsx(
    _journals: &[JournalExportRow],
    _invoices: &[InvoiceExportRow],
    _aging: &[ArAgingRow],
) -> Vec<u8> {
    unimplemented!("export_accounting_xlsx not implemented yet")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn double_entry_builders_produce_strictly_balanced_journals_and_reject_unbalanced() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 1).expect("d");
        let cid = Uuid::new_v4();

        // Prepaid invoice -> Dr 1120 AR, Cr 2130 Deferred Revenue, Cr 2110 PPN Keluaran
        let inv_j = build_invoice_issued_journal(
            Uuid::new_v4(),
            "INV/JKT/202603/000001",
            cid,
            None,
            d,
            BillingModel::Prepaid,
            Decimal::from_str("1000000.0000").expect("1m"),
            Decimal::from_str("110000.0000").expect("110k"),
            "IDR",
        )
        .expect("inv journal");
        let (dr, cr) = validate_journal_draft(&inv_j).expect("balanced");
        assert_eq!(dr.to_string(), "1110000.0000");
        assert_eq!(cr.to_string(), "1110000.0000");
        assert!(inv_j
            .lines
            .iter()
            .any(|l| l.account_code == COA_DEFERRED_REVENUE));

        // Payment with overpayment -> Dr 1110 Cash, Cr 1120 AR, Cr 2120 Deposit
        let pay_j = build_payment_received_journal(
            Uuid::new_v4(),
            "INV/JKT/202603/000001",
            cid,
            None,
            d,
            Decimal::from_str("1110000.0000").expect("applied"),
            Decimal::from_str("90000.0000").expect("overpay"),
            "IDR",
        )
        .expect("pay journal");
        let (dr2, cr2) = validate_journal_draft(&pay_j).expect("balanced");
        assert_eq!(dr2.to_string(), "1200000.0000");
        assert_eq!(cr2.to_string(), "1200000.0000");

        // Unbalanced draft must be rejected
        let mut bad = pay_j;
        bad.lines[0].debit = Decimal::from_str("1200001.0000").expect("bad");
        assert!(matches!(
            validate_journal_draft(&bad),
            Err(AccountingError::UnbalancedJournal { .. })
        ));
    }

    #[test]
    fn aging_buckets_classify_0_30_31_60_61_90_and_over_90_accurately() {
        let as_of = NaiveDate::from_ymd_opt(2026, 6, 15).expect("as_of");
        assert_eq!(
            classify_aging_bucket(NaiveDate::from_ymd_opt(2026, 6, 20).expect("d"), as_of),
            (0, AgingBucket::Days0To30)
        );
        assert_eq!(
            classify_aging_bucket(NaiveDate::from_ymd_opt(2026, 5, 16).expect("d"), as_of),
            (30, AgingBucket::Days0To30)
        );
        assert_eq!(
            classify_aging_bucket(NaiveDate::from_ymd_opt(2026, 5, 15).expect("d"), as_of),
            (31, AgingBucket::Days31To60)
        );
        assert_eq!(
            classify_aging_bucket(NaiveDate::from_ymd_opt(2026, 4, 15).expect("d"), as_of),
            (61, AgingBucket::Days61To90)
        );
        assert_eq!(
            classify_aging_bucket(NaiveDate::from_ymd_opt(2026, 3, 10).expect("d"), as_of),
            (97, AgingBucket::Over90Days)
        );
    }

    #[test]
    fn csv_and_xlsx_exports_include_coa_mapping_and_valid_ooxml_archive() {
        let j_rows = vec![JournalExportRow {
            entry_number: "JE/202603/0001".to_string(),
            entry_date: NaiveDate::from_ymd_opt(2026, 3, 1).expect("d"),
            reference_type: "invoice_issued".to_string(),
            account_code: COA_ACCOUNTS_RECEIVABLE.to_string(),
            account_name: "Piutang Usaha (AR)".to_string(),
            debit: Decimal::from_str("500000.0000").expect("500k"),
            credit: Decimal::from_str("0.0000").expect("0"),
            currency: "IDR".to_string(),
            memo: "Tagihan INV-1".to_string(),
        }];
        let inv_rows = vec![InvoiceExportRow {
            invoice_number: "INV/JKT/202603/000001".to_string(),
            customer_code: "CUST-01".to_string(),
            customer_name: "PT Contoh".to_string(),
            customer_segment: "corporate".to_string(),
            branch_code: "JKT".to_string(),
            issue_date: NaiveDate::from_ymd_opt(2026, 3, 1).expect("d"),
            due_date: NaiveDate::from_ymd_opt(2026, 3, 15).expect("d"),
            total_amount: Decimal::from_str("500000.0000").expect("500k"),
            paid_amount: Decimal::from_str("0.0000").expect("0"),
            status: "issued".to_string(),
            currency: "IDR".to_string(),
        }];
        let aging_rows = vec![ArAgingRow {
            invoice_id: Uuid::new_v4(),
            invoice_number: "INV/JKT/202603/000001".to_string(),
            customer_id: Uuid::new_v4(),
            customer_code: "CUST-01".to_string(),
            customer_name: "PT Contoh".to_string(),
            customer_segment: "corporate".to_string(),
            branch_id: None,
            branch_code: Some("JKT".to_string()),
            sales_user_id: None,
            due_date: NaiveDate::from_ymd_opt(2026, 3, 15).expect("d"),
            days_overdue: 45,
            bucket: AgingBucket::Days31To60,
            outstanding_amount: Decimal::from_str("500000.0000").expect("500k"),
            currency: "IDR".to_string(),
        }];

        let csv = export_journals_csv(&j_rows);
        assert!(csv.contains("account_code,account_name"));
        assert!(csv.contains("1120,Piutang Usaha (AR),500000.0000"));

        let aging_csv = export_ar_aging_csv(&aging_rows);
        assert!(aging_csv.contains("31-60,500000.0000"));

        let xlsx = export_accounting_xlsx(&j_rows, &inv_rows, &aging_rows);
        assert!(
            xlsx.starts_with(b"PK\x03\x04"),
            "valid ZIP/XLSX magic header"
        );
        let as_lossy = String::from_utf8_lossy(&xlsx);
        assert!(as_lossy.contains("xl/workbook.xml"));
        assert!(as_lossy.contains("xl/worksheets/sheet1.xml"));
        assert!(as_lossy.contains("xl/worksheets/sheet2.xml"));
        assert!(as_lossy.contains("xl/worksheets/sheet3.xml"));
    }
}
