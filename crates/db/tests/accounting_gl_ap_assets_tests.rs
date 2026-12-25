use chrono::NaiveDate;
use rust_decimal::Decimal;
use sqlx::PgPool;
use telcore_core::ManualJournalLineInput;
use telcore_db::accounting::gl_ap_assets::*;
use telcore_db::hr::*;

#[sqlx::test(migrations = "./migrations")]
async fn full_gl_closed_period_guard_fixed_asset_depreciation_and_hr_noc_shift_e2e(pool: PgPool) {
    // 1. Seed initial capital via manual journal (DR 1110 Kas / CR 3110 Modal)
    let cap_jid = post_manual_journal(
        &pool,
        PostManualJournalInput {
            entry_number: "JRN-CAP-31".into(),
            entry_date: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            description: "Setoran modal awal".into(),
            lines: vec![
                ManualJournalLineInput {
                    account_code: "1110".into(),
                    debit: Decimal::from(100_000_000),
                    credit: Decimal::ZERO,
                    memo: "Kas masuk modal".into(),
                },
                ManualJournalLineInput {
                    account_code: "3110".into(),
                    debit: Decimal::ZERO,
                    credit: Decimal::from(100_000_000),
                    memo: "Modal disetor".into(),
                },
            ],
            idempotency_key: "cap-31".into(),
        },
    )
    .await
    .expect("capital journal");
    assert!(!cap_jid.is_nil());

    // 2. AP Bill recorded & paid
    let bill = create_ap_bill(
        &pool,
        CreateApBillInput {
            bill_number: "AP-31-001".into(),
            vendor_name: "PT Upstream Bandwidth".into(),
            expense_account_code: "5220".into(),
            bill_date: NaiveDate::from_ymd_opt(2026, 12, 5).unwrap(),
            due_date: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
            amount: Decimal::from(10_000_000),
        },
    )
    .await
    .expect("ap bill");
    let paid_bill = pay_ap_bill(
        &pool,
        bill.id,
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
    )
    .await
    .expect("pay ap");
    assert_eq!(paid_bill.status, "paid");

    // 3. Register capital fixed asset (OLT 36M / 36 months = 1M/mo) & run monthly depreciation
    let asset = register_fixed_asset(
        &pool,
        RegisterFixedAssetInput {
            asset_code: "OLT-ZTE-C600-01".into(),
            name: "OLT ZTE C600 POP Medan".into(),
            asset_category: "olt".into(),
            acquisition_date: NaiveDate::from_ymd_opt(2026, 12, 2).unwrap(),
            acquisition_cost: Decimal::from(36_000_000),
            salvage_value: Decimal::ZERO,
            useful_life_months: 36,
        },
    )
    .await
    .expect("fixed asset");
    assert_eq!(asset.net_book_value, Decimal::from(36_000_000));

    let dep_run = run_monthly_depreciation(
        &pool,
        "2026-12",
        NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
    )
    .await
    .expect("dep run");
    assert_eq!(dep_run.assets_depreciated, 1);
    assert_eq!(dep_run.total_depreciation_amount, Decimal::from(1_000_000));

    // 4. Financial statements: Balance sheet MUST always balance (Assets == Liabilities + Equity)
    let st = get_financial_statements(&pool, None)
        .await
        .expect("statements");
    assert!(st.balance_sheet_balanced);
    assert_eq!(st.total_assets, st.total_liabilities + st.total_equity);
    assert_eq!(st.total_expenses, Decimal::from(11_000_000));

    // 5. Close accounting period 2026-12 -> posting new journal in Dec 2026 MUST be rejected
    let closed = close_accounting_period(
        &pool,
        "2026-12",
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
        None,
    )
    .await
    .expect("close period");
    assert_eq!(closed.status, "closed");

    let rejected = post_manual_journal(
        &pool,
        PostManualJournalInput {
            entry_number: "JRN-LATE-31".into(),
            entry_date: NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
            description: "Harus ditolak karena tutup buku".into(),
            lines: vec![
                ManualJournalLineInput {
                    account_code: "5220".into(),
                    debit: Decimal::from(500_000),
                    credit: Decimal::ZERO,
                    memo: "Late".into(),
                },
                ManualJournalLineInput {
                    account_code: "1110".into(),
                    debit: Decimal::ZERO,
                    credit: Decimal::from(500_000),
                    memo: "Late".into(),
                },
            ],
            idempotency_key: "late-31".into(),
        },
    )
    .await;
    assert!(
        rejected.is_err(),
        "posting to closed accounting period must be rejected"
    );

    // 6. HR Operational: Employee + 24/7 NOC Shift + Attendance + Payroll Recap
    let emp = create_employee(
        &pool,
        CreateEmployeeInput {
            employee_code: "EMP-NOC-01".into(),
            user_id: None,
            full_name: "Andi NOC 24/7".into(),
            department: "noc".into(),
            role_title: "NOC Engineer".into(),
            base_salary: Decimal::from(6_500_000),
            hourly_overtime_rate: Decimal::from(50_000),
            psb_incentive_rate: Decimal::from(100_000),
        },
    )
    .await
    .expect("emp");

    let shift_id = schedule_employee_shift(
        &pool,
        CreateShiftScheduleInput {
            employee_id: emp.id,
            shift_date: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
            shift_code: "malam".into(),
            start_time: "22:00".into(),
            end_time: "06:00".into(),
        },
    )
    .await
    .expect("shift");

    record_employee_attendance(
        &pool,
        RecordAttendanceInput {
            employee_id: emp.id,
            shift_schedule_id: Some(shift_id),
            attendance_date: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
            status: "present".into(),
            overtime_hours: Decimal::from(4),
            psb_installations_count: 3,
            notes: "Shift malam + 3 aktivasi".into(),
        },
    )
    .await
    .expect("attendance");

    let recap = get_monthly_payroll_recap(
        &pool,
        NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
    )
    .await
    .expect("recap");
    assert_eq!(recap.len(), 1);
    assert_eq!(recap[0].payroll.overtime_pay, Decimal::from(200_000));
    assert_eq!(
        recap[0].payroll.installation_incentive,
        Decimal::from(300_000)
    );
    assert_eq!(recap[0].payroll.gross_pay, Decimal::from(7_000_000));
}
