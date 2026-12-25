pub mod gl_ap_assets;
pub use gl_ap_assets::*;

use crate::BillingModel;
use chrono::NaiveDate;
use rust_decimal::{Decimal, RoundingStrategy};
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
    InventoryOpnameAdjustment,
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
            Self::InventoryOpnameAdjustment => "inventory_opname_adjustment",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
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

fn round4(val: Decimal) -> Decimal {
    let mut r = val.round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero);
    r.rescale(4);
    r
}

fn zero4() -> Decimal {
    Decimal::new(0, 4)
}

/// Validates double-entry invariants on a journal draft:
/// at least 2 lines, every line strictly one-sided, and `SUM(debit) == SUM(credit) > 0`.
pub fn validate_journal_draft(
    draft: &JournalEntryDraft,
) -> Result<(Decimal, Decimal), AccountingError> {
    if draft.idempotency_key.trim().is_empty() {
        return Err(AccountingError::InvalidEntry(
            "idempotency_key is required".to_string(),
        ));
    }
    if draft.lines.len() < 2 {
        return Err(AccountingError::InvalidEntry(
            "journal entry must contain at least 2 lines".to_string(),
        ));
    }

    let mut total_debit = zero4();
    let mut total_credit = zero4();

    for line in &draft.lines {
        if line.account_code.trim().is_empty() {
            return Err(AccountingError::InvalidEntry(
                "account_code is required on every journal line".to_string(),
            ));
        }
        if line.debit < Decimal::ZERO || line.credit < Decimal::ZERO {
            return Err(AccountingError::InvalidEntry(
                "debit and credit amounts must be non-negative".to_string(),
            ));
        }
        let is_dr = line.debit > Decimal::ZERO && line.credit == Decimal::ZERO;
        let is_cr = line.credit > Decimal::ZERO && line.debit == Decimal::ZERO;
        if !is_dr && !is_cr {
            return Err(AccountingError::InvalidEntry(
                "each journal line must have either debit > 0 or credit > 0 (not both)".to_string(),
            ));
        }
        total_debit = round4(total_debit + line.debit);
        total_credit = round4(total_credit + line.credit);
    }

    if total_debit <= Decimal::ZERO || total_debit != total_credit {
        return Err(AccountingError::UnbalancedJournal {
            debit: total_debit,
            credit: total_credit,
        });
    }

    Ok((total_debit, total_credit))
}

#[allow(clippy::too_many_arguments)]
pub fn build_invoice_issued_journal(
    invoice_id: Uuid,
    invoice_number: &str,
    customer_id: Uuid,
    branch_id: Option<Uuid>,
    entry_date: NaiveDate,
    billing_model: BillingModel,
    base_amount: Decimal,
    vat_amount: Decimal,
    currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    let base = round4(base_amount);
    let vat = round4(vat_amount);
    if base <= Decimal::ZERO || vat < Decimal::ZERO {
        return Err(AccountingError::InvalidEntry(
            "base_amount must be > 0 and vat_amount >= 0".to_string(),
        ));
    }
    let total_ar = round4(base + vat);
    let rev_account = match billing_model {
        BillingModel::Prepaid => COA_DEFERRED_REVENUE,
        BillingModel::Postpaid => COA_SERVICE_REVENUE,
    };

    let mut lines = vec![
        JournalLineDraft {
            account_code: COA_ACCOUNTS_RECEIVABLE.to_string(),
            debit: total_ar,
            credit: zero4(),
            memo: format!("Piutang invoice {invoice_number}"),
        },
        JournalLineDraft {
            account_code: rev_account.to_string(),
            debit: zero4(),
            credit: base,
            memo: format!("Pendapatan invoice {invoice_number}"),
        },
    ];
    if vat > Decimal::ZERO {
        lines.push(JournalLineDraft {
            account_code: COA_VAT_OUTPUT.to_string(),
            debit: zero4(),
            credit: vat,
            memo: format!("PPN Keluaran {invoice_number}"),
        });
    }

    let draft = JournalEntryDraft {
        entry_date,
        reference_type: JournalReferenceType::InvoiceIssued,
        reference_id: invoice_id,
        customer_id: Some(customer_id),
        branch_id,
        currency: currency.to_string(),
        description: format!("Pengakuan piutang invoice {invoice_number}"),
        idempotency_key: format!("je:invoice_issued:{invoice_id}"),
        lines,
    };
    validate_journal_draft(&draft)?;
    Ok(draft)
}

#[allow(clippy::too_many_arguments)]
pub fn build_payment_received_journal(
    payment_id: Uuid,
    invoice_number: &str,
    customer_id: Uuid,
    branch_id: Option<Uuid>,
    entry_date: NaiveDate,
    applied_amount: Decimal,
    overpayment_amount: Decimal,
    currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    let applied = round4(applied_amount);
    let overpay = round4(overpayment_amount);
    if applied < Decimal::ZERO || overpay < Decimal::ZERO || (applied + overpay) <= Decimal::ZERO {
        return Err(AccountingError::InvalidEntry(
            "payment amounts must be non-negative with positive total".to_string(),
        ));
    }
    let total_cash = round4(applied + overpay);

    let mut lines = vec![JournalLineDraft {
        account_code: COA_CASH_BANK.to_string(),
        debit: total_cash,
        credit: zero4(),
        memo: format!("Penerimaan kas/bank {invoice_number}"),
    }];
    if applied > Decimal::ZERO {
        lines.push(JournalLineDraft {
            account_code: COA_ACCOUNTS_RECEIVABLE.to_string(),
            debit: zero4(),
            credit: applied,
            memo: format!("Pelunasan piutang {invoice_number}"),
        });
    }
    if overpay > Decimal::ZERO {
        lines.push(JournalLineDraft {
            account_code: COA_CUSTOMER_DEPOSIT.to_string(),
            debit: zero4(),
            credit: overpay,
            memo: format!("Kelebihan bayar deposit {invoice_number}"),
        });
    }

    let draft = JournalEntryDraft {
        entry_date,
        reference_type: JournalReferenceType::PaymentReceived,
        reference_id: payment_id,
        customer_id: Some(customer_id),
        branch_id,
        currency: currency.to_string(),
        description: format!("Penerimaan pembayaran {invoice_number}"),
        idempotency_key: format!("je:payment_received:{payment_id}"),
        lines,
    };
    validate_journal_draft(&draft)?;
    Ok(draft)
}

#[allow(clippy::too_many_arguments)]
pub fn build_deposit_applied_journal(
    payment_id: Uuid,
    invoice_number: &str,
    customer_id: Uuid,
    branch_id: Option<Uuid>,
    entry_date: NaiveDate,
    offset_amount: Decimal,
    currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    let offset = round4(offset_amount);
    if offset <= Decimal::ZERO {
        return Err(AccountingError::InvalidEntry(
            "offset_amount must be > 0".to_string(),
        ));
    }
    let draft = JournalEntryDraft {
        entry_date,
        reference_type: JournalReferenceType::DepositApplied,
        reference_id: payment_id,
        customer_id: Some(customer_id),
        branch_id,
        currency: currency.to_string(),
        description: format!("Pemakaian deposit pelanggan untuk {invoice_number}"),
        idempotency_key: format!("je:deposit_applied:{payment_id}"),
        lines: vec![
            JournalLineDraft {
                account_code: COA_CUSTOMER_DEPOSIT.to_string(),
                debit: offset,
                credit: zero4(),
                memo: format!("Debit deposit {invoice_number}"),
            },
            JournalLineDraft {
                account_code: COA_ACCOUNTS_RECEIVABLE.to_string(),
                debit: zero4(),
                credit: offset,
                memo: format!("Offset piutang {invoice_number}"),
            },
        ],
    };
    validate_journal_draft(&draft)?;
    Ok(draft)
}

#[allow(clippy::too_many_arguments)]
pub fn build_credit_note_journal(
    adjustment_id: Uuid,
    note_number: &str,
    customer_id: Uuid,
    branch_id: Option<Uuid>,
    entry_date: NaiveDate,
    base_amount: Decimal,
    vat_amount: Decimal,
    currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    let base = round4(base_amount);
    let vat = round4(vat_amount);
    if base <= Decimal::ZERO || vat < Decimal::ZERO {
        return Err(AccountingError::InvalidEntry(
            "credit note base_amount must be > 0 and vat_amount >= 0".to_string(),
        ));
    }
    let total = round4(base + vat);
    let mut lines = vec![JournalLineDraft {
        account_code: COA_SALES_RETURNS.to_string(),
        debit: base,
        credit: zero4(),
        memo: format!("Nota kredit {note_number}"),
    }];
    if vat > Decimal::ZERO {
        lines.push(JournalLineDraft {
            account_code: COA_VAT_OUTPUT.to_string(),
            debit: vat,
            credit: zero4(),
            memo: format!("Koreksi PPN Keluaran {note_number}"),
        });
    }
    lines.push(JournalLineDraft {
        account_code: COA_ACCOUNTS_RECEIVABLE.to_string(),
        debit: zero4(),
        credit: total,
        memo: format!("Pengurangan piutang {note_number}"),
    });

    let draft = JournalEntryDraft {
        entry_date,
        reference_type: JournalReferenceType::CreditNoteApproved,
        reference_id: adjustment_id,
        customer_id: Some(customer_id),
        branch_id,
        currency: currency.to_string(),
        description: format!("Nota Kredit {note_number}"),
        idempotency_key: format!("je:credit_note:{adjustment_id}"),
        lines,
    };
    validate_journal_draft(&draft)?;
    Ok(draft)
}

#[allow(clippy::too_many_arguments)]
pub fn build_debit_note_journal(
    adjustment_id: Uuid,
    note_number: &str,
    customer_id: Uuid,
    branch_id: Option<Uuid>,
    entry_date: NaiveDate,
    base_amount: Decimal,
    vat_amount: Decimal,
    currency: &str,
) -> Result<JournalEntryDraft, AccountingError> {
    let base = round4(base_amount);
    let vat = round4(vat_amount);
    if base <= Decimal::ZERO || vat < Decimal::ZERO {
        return Err(AccountingError::InvalidEntry(
            "debit note base_amount must be > 0 and vat_amount >= 0".to_string(),
        ));
    }
    let total = round4(base + vat);
    let mut lines = vec![
        JournalLineDraft {
            account_code: COA_ACCOUNTS_RECEIVABLE.to_string(),
            debit: total,
            credit: zero4(),
            memo: format!("Penambahan piutang {note_number}"),
        },
        JournalLineDraft {
            account_code: COA_SERVICE_REVENUE.to_string(),
            debit: zero4(),
            credit: base,
            memo: format!("Nota debit {note_number}"),
        },
    ];
    if vat > Decimal::ZERO {
        lines.push(JournalLineDraft {
            account_code: COA_VAT_OUTPUT.to_string(),
            debit: zero4(),
            credit: vat,
            memo: format!("PPN Keluaran {note_number}"),
        });
    }

    let draft = JournalEntryDraft {
        entry_date,
        reference_type: JournalReferenceType::DebitNoteApproved,
        reference_id: adjustment_id,
        customer_id: Some(customer_id),
        branch_id,
        currency: currency.to_string(),
        description: format!("Nota Debit {note_number}"),
        idempotency_key: format!("je:debit_note:{adjustment_id}"),
        lines,
    };
    validate_journal_draft(&draft)?;
    Ok(draft)
}

pub fn classify_aging_bucket(due_date: NaiveDate, as_of_date: NaiveDate) -> (i64, AgingBucket) {
    let days = (as_of_date - due_date).num_days().max(0);
    let bucket = match days {
        0..=30 => AgingBucket::Days0To30,
        31..=60 => AgingBucket::Days31To60,
        61..=90 => AgingBucket::Days61To90,
        _ => AgingBucket::Over90Days,
    };
    (days, bucket)
}

fn csv_escape(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

pub fn export_journals_csv(rows: &[JournalExportRow]) -> String {
    let mut out = String::from(
        "entry_number,entry_date,reference_type,account_code,account_name,debit,credit,currency,memo\n",
    );
    for r in rows {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{}\n",
            csv_escape(&r.entry_number),
            r.entry_date.format("%Y-%m-%d"),
            csv_escape(&r.reference_type),
            csv_escape(&r.account_code),
            csv_escape(&r.account_name),
            round4(r.debit),
            round4(r.credit),
            csv_escape(&r.currency),
            csv_escape(&r.memo),
        ));
    }
    out
}

pub fn export_ar_aging_csv(rows: &[ArAgingRow]) -> String {
    let mut out = String::from(
        "invoice_number,customer_code,customer_name,customer_segment,branch_code,due_date,days_overdue,bucket,outstanding_amount,currency\n",
    );
    for r in rows {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            csv_escape(&r.invoice_number),
            csv_escape(&r.customer_code),
            csv_escape(&r.customer_name),
            csv_escape(&r.customer_segment),
            csv_escape(r.branch_code.as_deref().unwrap_or("")),
            r.due_date.format("%Y-%m-%d"),
            r.days_overdue,
            r.bucket.as_str(),
            round4(r.outstanding_amount),
            csv_escape(&r.currency),
        ));
    }
    out
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn build_worksheet_xml(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>",
    );
    xml.push_str("<row r=\"1\">");
    for h in headers {
        xml.push_str(&format!(
            "<c t=\"inlineStr\"><is><t>{}</t></is></c>",
            xml_escape(h)
        ));
    }
    xml.push_str("</row>");
    for (idx, row) in rows.iter().enumerate() {
        xml.push_str(&format!("<row r=\"{}\">", idx + 2));
        for cell in row {
            xml.push_str(&format!(
                "<c t=\"inlineStr\"><is><t>{}</t></is></c>",
                xml_escape(cell)
            ));
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn build_stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = Vec::new();
    let mut central_dir = Vec::new();

    for &(name, data) in files {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let local_offset = archive.len() as u32;

        // Local file header (PK\x03\x04)
        archive.extend_from_slice(&0x0403_4B50_u32.to_le_bytes());
        archive.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        archive.extend_from_slice(&0_u16.to_le_bytes()); // flags
        archive.extend_from_slice(&0_u16.to_le_bytes()); // method: STORE
        archive.extend_from_slice(&0_u16.to_le_bytes()); // mod time
        archive.extend_from_slice(&0_u16.to_le_bytes()); // mod date
        archive.extend_from_slice(&crc.to_le_bytes());
        archive.extend_from_slice(&size.to_le_bytes());
        archive.extend_from_slice(&size.to_le_bytes());
        archive.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        archive.extend_from_slice(&0_u16.to_le_bytes()); // extra len
        archive.extend_from_slice(name_bytes);
        archive.extend_from_slice(data);

        // Central directory header (PK\x01\x02)
        central_dir.extend_from_slice(&0x0201_4B50_u32.to_le_bytes());
        central_dir.extend_from_slice(&20_u16.to_le_bytes()); // version made by
        central_dir.extend_from_slice(&20_u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&0_u16.to_le_bytes()); // flags
        central_dir.extend_from_slice(&0_u16.to_le_bytes()); // method: STORE
        central_dir.extend_from_slice(&0_u16.to_le_bytes()); // mod time
        central_dir.extend_from_slice(&0_u16.to_le_bytes()); // mod date
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0_u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0_u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0_u16.to_le_bytes()); // disk start
        central_dir.extend_from_slice(&0_u16.to_le_bytes()); // internal attrs
        central_dir.extend_from_slice(&0_u32.to_le_bytes()); // external attrs
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = archive.len() as u32;
    let cd_size = central_dir.len() as u32;
    let count = files.len() as u16;
    archive.extend_from_slice(&central_dir);

    // End of central directory (PK\x05\x06)
    archive.extend_from_slice(&0x0605_4B50_u32.to_le_bytes());
    archive.extend_from_slice(&0_u16.to_le_bytes());
    archive.extend_from_slice(&0_u16.to_le_bytes());
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&count.to_le_bytes());
    archive.extend_from_slice(&cd_size.to_le_bytes());
    archive.extend_from_slice(&cd_offset.to_le_bytes());
    archive.extend_from_slice(&0_u16.to_le_bytes());

    archive
}

/// Generates a standards-compliant multi-sheet OOXML `.xlsx` workbook containing:
/// Sheet 1: `Journals` (with CoA mapping), Sheet 2: `Invoices`, Sheet 3: `AR_Aging`.
pub fn export_accounting_xlsx(
    journals: &[JournalExportRow],
    invoices: &[InvoiceExportRow],
    aging: &[ArAgingRow],
) -> Vec<u8> {
    let sheet1_rows: Vec<Vec<String>> = journals
        .iter()
        .map(|r| {
            vec![
                r.entry_number.clone(),
                r.entry_date.format("%Y-%m-%d").to_string(),
                r.reference_type.clone(),
                r.account_code.clone(),
                r.account_name.clone(),
                round4(r.debit).to_string(),
                round4(r.credit).to_string(),
                r.currency.clone(),
                r.memo.clone(),
            ]
        })
        .collect();
    let sheet1 = build_worksheet_xml(
        &[
            "entry_number",
            "entry_date",
            "reference_type",
            "account_code",
            "account_name",
            "debit",
            "credit",
            "currency",
            "memo",
        ],
        &sheet1_rows,
    );

    let sheet2_rows: Vec<Vec<String>> = invoices
        .iter()
        .map(|r| {
            vec![
                r.invoice_number.clone(),
                r.customer_code.clone(),
                r.customer_name.clone(),
                r.customer_segment.clone(),
                r.branch_code.clone(),
                r.issue_date.format("%Y-%m-%d").to_string(),
                r.due_date.format("%Y-%m-%d").to_string(),
                round4(r.total_amount).to_string(),
                round4(r.paid_amount).to_string(),
                r.status.clone(),
                r.currency.clone(),
            ]
        })
        .collect();
    let sheet2 = build_worksheet_xml(
        &[
            "invoice_number",
            "customer_code",
            "customer_name",
            "customer_segment",
            "branch_code",
            "issue_date",
            "due_date",
            "total_amount",
            "paid_amount",
            "status",
            "currency",
        ],
        &sheet2_rows,
    );

    let sheet3_rows: Vec<Vec<String>> = aging
        .iter()
        .map(|r| {
            vec![
                r.invoice_number.clone(),
                r.customer_code.clone(),
                r.customer_name.clone(),
                r.customer_segment.clone(),
                r.branch_code.clone().unwrap_or_default(),
                r.due_date.format("%Y-%m-%d").to_string(),
                r.days_overdue.to_string(),
                r.bucket.as_str().to_string(),
                round4(r.outstanding_amount).to_string(),
                r.currency.clone(),
            ]
        })
        .collect();
    let sheet3 = build_worksheet_xml(
        &[
            "invoice_number",
            "customer_code",
            "customer_name",
            "customer_segment",
            "branch_code",
            "due_date",
            "days_overdue",
            "bucket",
            "outstanding_amount",
            "currency",
        ],
        &sheet3_rows,
    );

    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
<Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
<Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
<Override PartName=\"/xl/worksheets/sheet3.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
</Types>";

    let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
</Relationships>";

    let workbook = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
<sheets>\
<sheet name=\"Journals\" sheetId=\"1\" r:id=\"rId1\"/>\
<sheet name=\"Invoices\" sheetId=\"2\" r:id=\"rId2\"/>\
<sheet name=\"AR_Aging\" sheetId=\"3\" r:id=\"rId3\"/>\
</sheets>\
</workbook>";

    let workbook_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet2.xml\"/>\
<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet3.xml\"/>\
</Relationships>";

    build_stored_zip(&[
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
        ("xl/worksheets/sheet2.xml", sheet2.as_bytes()),
        ("xl/worksheets/sheet3.xml", sheet3.as_bytes()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn double_entry_builders_produce_strictly_balanced_journals_and_reject_unbalanced() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 1).expect("d");
        let cid = Uuid::new_v4();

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
