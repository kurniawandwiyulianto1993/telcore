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

fn map_customer_pg_error(err: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(ref db_err) = err {
        match db_err.code().as_deref() {
            Some("23505") => {
                return DbError::Conflict(
                    "duplicate customer_code, NIK, NPWP, or storage_key".to_string(),
                )
            }
            Some("23503") => {
                return DbError::Validation("referenced customer or branch not found".to_string())
            }
            Some("23514") => {
                return DbError::Validation("invalid enum or check constraint value".to_string())
            }
            _ => {}
        }
    }
    DbError::Sqlx(err)
}

pub struct CustomerRepo;

impl CustomerRepo {
    pub async fn create_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        input: CreateCustomerInput,
    ) -> Result<CustomerRecord, DbError> {
        let full_name = input.full_name.trim().to_string();
        let phone = input.phone.trim().to_string();
        let billing_address = input.billing_address.trim().to_string();
        if full_name.is_empty() || phone.is_empty() || billing_address.is_empty() {
            return Err(DbError::Validation(
                "full_name, phone, and billing_address must not be empty".to_string(),
            ));
        }

        let tech_json = input
            .technical_contact
            .as_ref()
            .and_then(|c| serde_json::to_value(c).ok());
        let fin_json = input
            .finance_contact
            .as_ref()
            .and_then(|c| serde_json::to_value(c).ok());

        let nik = input.identity.nik.as_ref().map(|n| n.as_str().to_string());
        let npwp = input.identity.npwp.as_ref().map(|n| n.as_str().to_string());

        let record = sqlx::query_as!(
            CustomerRecord,
            r#"
            INSERT INTO customers (
                customer_code,
                customer_type,
                full_name,
                company_name,
                nik,
                npwp,
                phone,
                email,
                billing_address,
                technical_contact,
                finance_contact
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
            RETURNING
                id,
                customer_code,
                customer_type,
                full_name,
                company_name,
                nik,
                npwp,
                phone,
                email,
                billing_address,
                technical_contact,
                finance_contact,
                is_active,
                created_at,
                updated_at
            "#,
            input.customer_code.as_str(),
            input.identity.customer_type.as_str(),
            full_name,
            input.identity.company_name,
            nik,
            npwp,
            phone,
            input.email,
            billing_address,
            tech_json,
            fin_json,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(map_customer_pg_error)?;

        Ok(record)
    }

    pub async fn get_by_id(pool: &PgPool, id: Uuid) -> Result<Option<CustomerDetail>, DbError> {
        let customer = sqlx::query_as!(
            CustomerRecord,
            r#"
            SELECT
                id,
                customer_code,
                customer_type,
                full_name,
                company_name,
                nik,
                npwp,
                phone,
                email,
                billing_address,
                technical_contact,
                finance_contact,
                is_active,
                created_at,
                updated_at
            FROM customers
            WHERE id = $1
            "#,
            id,
        )
        .fetch_optional(pool)
        .await?;

        let Some(customer) = customer else {
            return Ok(None);
        };

        let service_locations = sqlx::query_as!(
            ServiceLocationRecord,
            r#"
            SELECT
                id,
                customer_id,
                branch_id,
                site_label,
                installation_address,
                site_contact,
                is_active,
                created_at,
                updated_at
            FROM customer_service_locations
            WHERE customer_id = $1
            ORDER BY created_at ASC
            "#,
            id,
        )
        .fetch_all(pool)
        .await?;

        let documents = sqlx::query_as!(
            CustomerDocumentRecord,
            r#"
            SELECT
                id,
                customer_id,
                document_type,
                file_name,
                content_type,
                storage_key,
                size_bytes,
                uploaded_by,
                created_at
            FROM customer_documents
            WHERE customer_id = $1
            ORDER BY created_at DESC
            "#,
            id,
        )
        .fetch_all(pool)
        .await?;

        Ok(Some(CustomerDetail {
            customer,
            service_locations,
            documents,
        }))
    }

    pub async fn find_raw_by_id_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
    ) -> Result<Option<CustomerRecord>, DbError> {
        let record = sqlx::query_as!(
            CustomerRecord,
            r#"
            SELECT
                id,
                customer_code,
                customer_type,
                full_name,
                company_name,
                nik,
                npwp,
                phone,
                email,
                billing_address,
                technical_contact,
                finance_contact,
                is_active,
                created_at,
                updated_at
            FROM customers
            WHERE id = $1
            FOR UPDATE
            "#,
            id,
        )
        .fetch_optional(&mut **tx)
        .await?;
        Ok(record)
    }

    pub async fn update_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
        input: UpdateCustomerInput,
    ) -> Result<Option<CustomerRecord>, DbError> {
        let full_name = input.full_name.trim().to_string();
        let phone = input.phone.trim().to_string();
        let billing_address = input.billing_address.trim().to_string();
        if full_name.is_empty() || phone.is_empty() || billing_address.is_empty() {
            return Err(DbError::Validation(
                "full_name, phone, and billing_address must not be empty".to_string(),
            ));
        }

        let tech_json = input
            .technical_contact
            .as_ref()
            .and_then(|c| serde_json::to_value(c).ok());
        let fin_json = input
            .finance_contact
            .as_ref()
            .and_then(|c| serde_json::to_value(c).ok());

        let nik = input.identity.nik.as_ref().map(|n| n.as_str().to_string());
        let npwp = input.identity.npwp.as_ref().map(|n| n.as_str().to_string());

        let updated = sqlx::query_as!(
            CustomerRecord,
            r#"
            UPDATE customers
            SET customer_type = $2,
                full_name = $3,
                company_name = $4,
                nik = $5,
                npwp = $6,
                phone = $7,
                email = $8,
                billing_address = $9,
                technical_contact = $10,
                finance_contact = $11,
                is_active = $12,
                updated_at = NOW()
            WHERE id = $1
            RETURNING
                id,
                customer_code,
                customer_type,
                full_name,
                company_name,
                nik,
                npwp,
                phone,
                email,
                billing_address,
                technical_contact,
                finance_contact,
                is_active,
                created_at,
                updated_at
            "#,
            id,
            input.identity.customer_type.as_str(),
            full_name,
            input.identity.company_name,
            nik,
            npwp,
            phone,
            input.email,
            billing_address,
            tech_json,
            fin_json,
            input.is_active,
        )
        .fetch_optional(&mut **tx)
        .await
        .map_err(map_customer_pg_error)?;

        Ok(updated)
    }

    pub async fn add_service_location_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        input: NewServiceLocationInput,
    ) -> Result<ServiceLocationRecord, DbError> {
        let site_label = input.site_label.trim().to_string();
        let installation_address = input.installation_address.trim().to_string();
        if site_label.is_empty() || installation_address.is_empty() {
            return Err(DbError::Validation(
                "site_label and installation_address must not be empty".to_string(),
            ));
        }
        let contact_json = input
            .site_contact
            .as_ref()
            .and_then(|c| serde_json::to_value(c).ok());

        let row = sqlx::query_as!(
            ServiceLocationRecord,
            r#"
            INSERT INTO customer_service_locations (
                customer_id,
                branch_id,
                site_label,
                installation_address,
                site_contact
            )
            VALUES ($1, $2, $3, $4, $5)
            RETURNING
                id,
                customer_id,
                branch_id,
                site_label,
                installation_address,
                site_contact,
                is_active,
                created_at,
                updated_at
            "#,
            input.customer_id,
            input.branch_id,
            site_label,
            installation_address,
            contact_json,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(map_customer_pg_error)?;

        Ok(row)
    }

    pub async fn add_document_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        input: NewCustomerDocumentInput,
    ) -> Result<CustomerDocumentRecord, DbError> {
        let file_name = input.file_name.trim().to_string();
        let content_type = input.content_type.trim().to_string();
        if file_name.is_empty() || content_type.is_empty() || input.size_bytes < 0 {
            return Err(DbError::Validation(
                "file_name, content_type, and non-negative size_bytes are required".to_string(),
            ));
        }

        let row = sqlx::query_as!(
            CustomerDocumentRecord,
            r#"
            INSERT INTO customer_documents (
                customer_id,
                document_type,
                file_name,
                content_type,
                storage_key,
                size_bytes,
                uploaded_by
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            RETURNING
                id,
                customer_id,
                document_type,
                file_name,
                content_type,
                storage_key,
                size_bytes,
                uploaded_by,
                created_at
            "#,
            input.customer_id,
            input.document_type.trim().to_ascii_lowercase(),
            file_name,
            content_type,
            input.storage_key,
            input.size_bytes,
            input.uploaded_by,
        )
        .fetch_one(&mut **tx)
        .await
        .map_err(map_customer_pg_error)?;

        Ok(row)
    }

    pub async fn search(
        pool: &PgPool,
        filter: CustomerSearchFilter,
    ) -> Result<Vec<CustomerRecord>, DbError> {
        let limit = filter.limit.clamp(1, 200);
        let pattern = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|q| format!("%{}%", q.to_ascii_lowercase()));
        let cust_type = filter.customer_type.map(|t| t.as_str().to_string());

        let rows = sqlx::query_as!(
            CustomerRecord,
            r#"
            SELECT
                c.id,
                c.customer_code,
                c.customer_type,
                c.full_name,
                c.company_name,
                c.nik,
                c.npwp,
                c.phone,
                c.email,
                c.billing_address,
                c.technical_contact,
                c.finance_contact,
                c.is_active,
                c.created_at,
                c.updated_at
            FROM customers c
            WHERE ($1::text IS NULL OR (
                LOWER(c.customer_code) LIKE $1
                OR LOWER(c.full_name) LIKE $1
                OR LOWER(COALESCE(c.company_name, '')) LIKE $1
                OR LOWER(COALESCE(c.nik, '')) LIKE $1
                OR LOWER(COALESCE(c.npwp, '')) LIKE $1
                OR LOWER(c.phone) LIKE $1
            ))
              AND ($2::text IS NULL OR c.customer_type = $2)
              AND ($3::uuid IS NULL OR EXISTS (
                SELECT 1
                FROM customer_service_locations l
                WHERE l.customer_id = c.id
                  AND l.branch_id = $3
              ))
            ORDER BY c.created_at DESC
            LIMIT $4
            "#,
            pattern,
            cust_type,
            filter.branch_id,
            limit,
        )
        .fetch_all(pool)
        .await?;

        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::branches::{BranchRepo, CreateBranchInput};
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
