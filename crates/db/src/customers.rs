use crate::DbError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
use telcore_core::{ContactPerson, CustomerCode, CustomerType, ValidatedCustomerIdentity};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerRecord {
    pub id: Uuid,
    pub customer_code: String,
    pub customer_type: String,
    pub full_name: String,
    pub company_name: Option<String>,
    pub nik: Option<String>,
    pub npwp: Option<String>,
    pub phone: String,
    pub email: Option<String>,
    pub billing_address: String,
    pub technical_contact: Option<Value>,
    pub finance_contact: Option<Value>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceLocationRecord {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub branch_id: Uuid,
    pub site_label: String,
    pub installation_address: String,
    pub site_contact: Option<Value>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerDocumentRecord {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub document_type: String,
    pub file_name: String,
    pub content_type: String,
    pub storage_key: String,
    pub size_bytes: i64,
    pub uploaded_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerDetail {
    pub customer: CustomerRecord,
    pub service_locations: Vec<ServiceLocationRecord>,
    pub documents: Vec<CustomerDocumentRecord>,
}

#[derive(Debug, Clone)]
pub struct CreateCustomerInput {
    pub customer_code: CustomerCode,
    pub identity: ValidatedCustomerIdentity,
    pub full_name: String,
    pub phone: String,
    pub email: Option<String>,
    pub billing_address: String,
    pub technical_contact: Option<ContactPerson>,
    pub finance_contact: Option<ContactPerson>,
}

#[derive(Debug, Clone)]
pub struct UpdateCustomerInput {
    pub identity: ValidatedCustomerIdentity,
    pub full_name: String,
    pub phone: String,
    pub email: Option<String>,
    pub billing_address: String,
    pub technical_contact: Option<ContactPerson>,
    pub finance_contact: Option<ContactPerson>,
    pub is_active: bool,
}

#[derive(Debug, Clone)]
pub struct NewServiceLocationInput {
    pub customer_id: Uuid,
    pub branch_id: Uuid,
    pub site_label: String,
    pub installation_address: String,
    pub site_contact: Option<ContactPerson>,
}

#[derive(Debug, Clone)]
pub struct NewCustomerDocumentInput {
    pub customer_id: Uuid,
    pub document_type: String,
    pub file_name: String,
    pub content_type: String,
    pub storage_key: String,
    pub size_bytes: i64,
    pub uploaded_by: Option<Uuid>,
}

#[derive(Debug, Clone, Default)]
pub struct CustomerSearchFilter {
    pub query: Option<String>,
    pub customer_type: Option<CustomerType>,
    pub branch_id: Option<Uuid>,
    pub limit: i64,
}

pub struct CustomerRepo;

impl CustomerRepo {
    pub async fn create_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _input: CreateCustomerInput,
    ) -> Result<CustomerRecord, DbError> {
        todo!("implement CustomerRepo::create_in_tx")
    }

    pub async fn get_by_id(
        _pool: &PgPool,
        _id: Uuid,
    ) -> Result<Option<CustomerDetail>, DbError> {
        todo!("implement CustomerRepo::get_by_id")
    }

    pub async fn find_raw_by_id_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _id: Uuid,
    ) -> Result<Option<CustomerRecord>, DbError> {
        todo!("implement CustomerRepo::find_raw_by_id_in_tx")
    }

    pub async fn update_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _id: Uuid,
        _input: UpdateCustomerInput,
    ) -> Result<Option<CustomerRecord>, DbError> {
        todo!("implement CustomerRepo::update_in_tx")
    }

    pub async fn add_service_location_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _input: NewServiceLocationInput,
    ) -> Result<ServiceLocationRecord, DbError> {
        todo!("implement CustomerRepo::add_service_location_in_tx")
    }

    pub async fn add_document_in_tx(
        _tx: &mut Transaction<'_, Postgres>,
        _input: NewCustomerDocumentInput,
    ) -> Result<CustomerDocumentRecord, DbError> {
        todo!("implement CustomerRepo::add_document_in_tx")
    }

    pub async fn search(
        _pool: &PgPool,
        _filter: CustomerSearchFilter,
    ) -> Result<Vec<CustomerRecord>, DbError> {
        todo!("implement CustomerRepo::search")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::branches::{BranchRepo, CreateBranchInput};
    use telcore_core::{validate_customer_identity, BranchCode};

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
}
