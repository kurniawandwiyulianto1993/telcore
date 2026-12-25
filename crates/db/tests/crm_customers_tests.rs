use sqlx::PgPool;
use telcore_core::{validate_customer_identity, BranchCode};
use telcore_core::{ContactPerson, CustomerCode, CustomerType};
use telcore_db::crm::customers::*;
use telcore_db::platform::branches::{BranchRepo, CreateBranchInput};

#[sqlx::test(migrations = "./migrations")]
async fn customer_supports_multiple_service_locations_across_branches_and_fast_search(
    pool: PgPool,
) {
    let b1 = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("MDN-01").expect("code"),
            name: "Cabang Medan".to_string(),
            region: None,
            address: None,
        },
    )
    .await
    .expect("b1");

    let b2 = BranchRepo::create(
        &pool,
        CreateBranchInput {
            code: BranchCode::parse("BNJ-01").expect("code"),
            name: "Cabang Binjai".to_string(),
            region: None,
            address: None,
        },
    )
    .await
    .expect("b2");

    let mut tx = pool.begin().await.expect("tx");
    let corp = CustomerRepo::create_in_tx(
        &mut tx,
        CreateCustomerInput {
            customer_code: CustomerCode::parse("CUST-CORP-001").expect("code"),
            identity: validate_customer_identity(
                CustomerType::Corporate,
                Some("PT Nusantara Fiber"),
                None,
                Some("01.234.567.8-901.000"),
            )
            .expect("identity"),
            full_name: "Budi Santoso".to_string(),
            phone: "081234567890".to_string(),
            email: Some("noc@nusantarafiber.id".to_string()),
            billing_address: "Jl. Jenderal Sudirman No. 10, Medan".to_string(),
            technical_contact: Some(ContactPerson {
                name: "Andi Tech".to_string(),
                email: Some("andi@nusantarafiber.id".to_string()),
                phone: "081111111111".to_string(),
            }),
            finance_contact: Some(ContactPerson {
                name: "Siti Finance".to_string(),
                email: Some("siti@nusantarafiber.id".to_string()),
                phone: "082222222222".to_string(),
            }),
        },
    )
    .await
    .expect("create corp");

    // Attach 2 independent service locations in 2 different branches
    let loc1 = CustomerRepo::add_service_location_in_tx(
        &mut tx,
        NewServiceLocationInput {
            customer_id: corp.id,
            branch_id: b1.id,
            site_label: "HQ Medan".to_string(),
            installation_address: "Jl. Gatot Subroto No. 5, Medan".to_string(),
            site_contact: None,
        },
    )
    .await
    .expect("loc1");

    let loc2 = CustomerRepo::add_service_location_in_tx(
        &mut tx,
        NewServiceLocationInput {
            customer_id: corp.id,
            branch_id: b2.id,
            site_label: "Gudang Binjai".to_string(),
            installation_address: "Jl. Soekarno Hatta No. 88, Binjai".to_string(),
            site_contact: None,
        },
    )
    .await
    .expect("loc2");

    let _doc = CustomerRepo::add_document_in_tx(
        &mut tx,
        NewCustomerDocumentInput {
            customer_id: corp.id,
            document_type: "npwp".to_string(),
            file_name: "npwp-nusantara.pdf".to_string(),
            content_type: "application/pdf".to_string(),
            storage_key: "customers/corp-001/npwp-nusantara.pdf".to_string(),
            size_bytes: 204_800,
            uploaded_by: None,
        },
    )
    .await
    .expect("doc");

    tx.commit().await.expect("commit");

    let detail = CustomerRepo::get_by_id(&pool, corp.id)
        .await
        .expect("get detail")
        .expect("exists");
    assert_eq!(detail.service_locations.len(), 2);
    assert_ne!(loc1.branch_id, loc2.branch_id);
    assert_eq!(detail.documents.len(), 1);

    // Search by NPWP
    let by_npwp = CustomerRepo::search(
        &pool,
        CustomerSearchFilter {
            query: Some("012345678901000".to_string()),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("search npwp");
    assert_eq!(by_npwp.len(), 1);
    assert_eq!(by_npwp[0].id, corp.id);

    // Search by branch_id b2
    let by_branch = CustomerRepo::search(
        &pool,
        CustomerSearchFilter {
            branch_id: Some(b2.id),
            limit: 10,
            ..Default::default()
        },
    )
    .await
    .expect("search branch");
    assert_eq!(by_branch.len(), 1);
    assert_eq!(by_branch[0].id, corp.id);
}
