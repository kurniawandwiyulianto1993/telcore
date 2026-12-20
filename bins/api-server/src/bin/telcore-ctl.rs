use anyhow::{Context, Result};
use api_server::admin_cli::{
    bootstrap_admin, health_audit, parse_cli_command, rotate_master_key, CliCommand,
};
use telcore_core::MasterKey;
use telcore_db::{create_pool, DbConfig};

#[tokio::main]
async fn main() -> Result<()> {
    let _ = dotenvy::dotenv();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = parse_cli_command(&args, |k| std::env::var(k).ok())?;

    let database_url =
        std::env::var("DATABASE_URL").context("DATABASE_URL must be set for telcore-ctl")?;
    let max_connections = std::env::var("DB_MAX_CONNECTIONS")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v >= 1)
        .unwrap_or(5);

    let pool = create_pool(&DbConfig {
        database_url,
        max_connections,
    })
    .await
    .context("connect PostgreSQL")?;

    match cmd {
        CliCommand::BootstrapAdmin {
            username,
            email,
            password,
            full_name,
        } => {
            let outcome = bootstrap_admin(&pool, &username, &email, &password, &full_name).await?;
            println!("{}", serde_json::to_string_pretty(&outcome)?);
        }
        CliCommand::RotateMasterKey => {
            let old_raw = std::env::var("OLD_MASTER_KEY")
                .context("OLD_MASTER_KEY must be set for rotate-master-key")?;
            let new_raw = std::env::var("NEW_MASTER_KEY")
                .context("NEW_MASTER_KEY must be set for rotate-master-key")?;
            let old_key = MasterKey::parse(&old_raw).context("parse OLD_MASTER_KEY")?;
            let new_key = MasterKey::parse(&new_raw).context("parse NEW_MASTER_KEY")?;
            let report = rotate_master_key(&pool, &old_key, &new_key).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        CliCommand::HealthAudit => {
            let report = health_audit(&pool).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
    }

    Ok(())
}
