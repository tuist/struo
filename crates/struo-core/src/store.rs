use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use sea_orm::sqlx::sqlite::{SqliteJournalMode, SqliteSynchronous};
use sea_orm::{ConnectOptions, Database, DatabaseConnection};
use sea_orm_migration::MigratorTrait;

use crate::evidence::migration::Migrator;

#[derive(Debug, Clone)]
pub struct WorkspaceStore {
    path: PathBuf,
}

impl WorkspaceStore {
    pub fn open(workspace: impl AsRef<Path>) -> Self {
        Self {
            path: workspace.as_ref().join(".struo").join("struo.sqlite"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub async fn connect(&self) -> Result<DatabaseConnection> {
        if let Some(parent) = self.path.parent() {
            create_state_directory(parent)?;
        }
        let mut options = ConnectOptions::new(sqlite_url(&self.path)?);
        // A build appends evidence as each target finishes, so a commit that
        // waits for the disk holds up the targets behind it. The write-ahead
        // log commits without syncing and still cannot be torn by a crash; at
        // worst a power loss drops the last records written.
        options.map_sqlx_sqlite_opts(|sqlite| {
            sqlite
                .journal_mode(SqliteJournalMode::Wal)
                .synchronous(SqliteSynchronous::Normal)
        });
        let db = Database::connect(options)
            .await
            .with_context(|| format!("opening Struo database `{}`", self.path.display()))?;
        Migrator::up(&db, None)
            .await
            .with_context(|| format!("migrating Struo database `{}`", self.path.display()))?;
        Ok(db)
    }
}

/// Create the `.struo` directory of `workspace`, ignored by Git.
pub fn ignore_state_directory(workspace: &Path) -> Result<()> {
    create_state_directory(&workspace.join(".struo"))
}

fn create_state_directory(directory: &Path) -> Result<()> {
    std::fs::create_dir_all(directory)
        .with_context(|| format!("creating Struo state directory `{}`", directory.display()))?;
    // The state directory is local cache, so keep it out of version
    // control in projects that never mention Struo in their ignores.
    let ignore = directory.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(&ignore, "*\n")
            .with_context(|| format!("writing Struo state ignore file `{}`", ignore.display()))?;
    }
    Ok(())
}

fn sqlite_url(path: &Path) -> Result<String> {
    let path = path
        .to_str()
        .ok_or_else(|| anyhow!("Struo database path must be UTF-8"))?;
    Ok(format!("sqlite://{path}?mode=rwc"))
}

#[cfg(test)]
mod tests {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};

    use super::*;

    #[tokio::test]
    async fn database_clients_share_sqlite_with_the_wal_reset_fix() {
        let tmp = tempfile::TempDir::new().unwrap();
        let database = WorkspaceStore::open(tmp.path()).connect().await.unwrap();
        let row = database
            .query_one(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT sqlite_version() AS version".to_owned(),
            ))
            .await
            .unwrap()
            .unwrap();
        let version: String = row.try_get("", "version").unwrap();
        assert_eq!(version, rusqlite::version());
        assert!(rusqlite::version_number() >= 3_051_003);
        database.close().await.unwrap();
    }
}
