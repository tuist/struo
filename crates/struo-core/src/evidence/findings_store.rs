use anyhow::{bail, Context, Result};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    TransactionTrait,
};
use serde::Serialize;

use super::findings_entity::{exclusion_checks, findings};
use super::store::evidence_database_lock;
use super::{EvidenceStore, FindingsRecord};

/// Filters a findings query applies in SQL.
#[derive(Debug, Clone, Default)]
pub struct FindingsFilter {
    /// A target id; `Some(None)` selects whole-workspace reviews.
    pub subject: Option<Option<String>>,
    pub status: Option<String>,
    /// `kind:identity`, or a bare identity matching any kind.
    pub concluded_by: Option<String>,
    pub created_after_unix_ms: Option<i64>,
    /// Returns records oldest first, after the one with this id, so callers
    /// can page through every record. Record ids are `UUIDv7`, ordered by
    /// creation time.
    pub after_id: Option<String>,
    pub oldest_first: bool,
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct ImportOutcome {
    pub imported: usize,
    pub already_present: usize,
}

/// One subject and reviewer, the unit `--stale` reports on.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FindingsGroup {
    pub subject: Option<String>,
    pub kind: String,
    pub identity: String,
}

impl EvidenceStore {
    pub fn append_findings<'a>(
        &'a self,
        record: &'a FindingsRecord,
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let lock = evidence_database_lock(self.path());
            let _guard = lock.lock().await;
            let db = self.database().await?;
            findings::Entity::insert(active_model(record)?)
                .exec(db)
                .await
                .context("writing findings record")?;
            Ok(())
        })
    }

    /// Inserts imported records in one transaction, skipping ids already
    /// present with the same content digest and refusing, without storing
    /// any record, ids present with a different one. `records` yields one
    /// record at a time so a large import stays out of memory.
    pub async fn import_findings(
        &self,
        records: impl Iterator<Item = Result<FindingsRecord>>,
    ) -> Result<ImportOutcome> {
        let lock = evidence_database_lock(self.path());
        let _guard = lock.lock().await;
        let db = self.database().await?;
        let transaction = db.begin().await.context("starting evidence transaction")?;
        let mut outcome = ImportOutcome::default();
        for record in records {
            let record = &record?;
            let existing = findings::Entity::find_by_id(record.id.clone())
                .one(&transaction)
                .await
                .context("reading findings record")?;
            match existing {
                Some(existing) if existing.content_digest == record.content_digest => {
                    outcome.already_present += 1;
                }
                Some(_) => bail!(
                    "findings record `{}` already exists with different content; refusing to import it",
                    record.id
                ),
                None => {
                    findings::Entity::insert(active_model(record)?)
                        .exec(&transaction)
                        .await
                        .context("writing findings record")?;
                    outcome.imported += 1;
                }
            }
        }
        transaction
            .commit()
            .await
            .context("committing evidence transaction")?;
        Ok(outcome)
    }

    /// Findings records matching `filter`, newest first.
    pub fn load_findings<'a>(
        &'a self,
        filter: &'a FindingsFilter,
    ) -> futures::future::BoxFuture<'a, Result<Vec<FindingsRecord>>> {
        Box::pin(async move {
            if !self.path().exists() {
                return Ok(Vec::new());
            }
            let lock = evidence_database_lock(self.path());
            let _guard = lock.lock().await;
            let db = self.database().await?;
            let mut query = findings::Entity::find();
            match &filter.subject {
                Some(Some(subject)) => query = query.filter(findings::Column::Subject.eq(subject)),
                Some(None) => query = query.filter(findings::Column::Subject.is_null()),
                None => {}
            }
            if let Some(status) = &filter.status {
                query = query.filter(findings::Column::Status.eq(status));
            }
            if let Some(concluded_by) = &filter.concluded_by {
                query = match concluded_by.split_once(':') {
                    Some((kind, identity)) => query
                        .filter(findings::Column::ConcludedByKind.eq(kind))
                        .filter(findings::Column::ConcludedByIdentity.eq(identity)),
                    None => query.filter(findings::Column::ConcludedByIdentity.eq(concluded_by)),
                };
            }
            if let Some(after) = filter.created_after_unix_ms {
                query = query.filter(findings::Column::CreatedAtUnixMs.gt(after));
            }
            if let Some(after) = &filter.after_id {
                query = query.filter(findings::Column::Id.gt(after.as_str()));
            }
            query = if filter.oldest_first {
                query.order_by_asc(findings::Column::Id)
            } else {
                query
                    .order_by_desc(findings::Column::CreatedAtUnixMs)
                    .order_by_desc(Expr::cust("rowid"))
            };
            let models =
                query.limit(filter.limit).all(db).await.with_context(|| {
                    format!("reading findings from `{}`", self.path().display())
                })?;
            models
                .into_iter()
                .map(|model| {
                    serde_json::from_str(&model.body_json)
                        .with_context(|| format!("decoding findings record `{}`", model.id))
                })
                .collect()
        })
    }

    /// The distinct subject and reviewer pairs among records matching
    /// `filter`, sorted.
    pub fn findings_groups<'a>(
        &'a self,
        filter: &'a FindingsFilter,
    ) -> futures::future::BoxFuture<'a, Result<Vec<FindingsGroup>>> {
        Box::pin(async move {
            if !self.path().exists() {
                return Ok(Vec::new());
            }
            let mut unlimited = filter.clone();
            unlimited.limit = None;
            let lock = evidence_database_lock(self.path());
            let _guard = lock.lock().await;
            let db = self.database().await?;
            let mut query = findings::Entity::find()
                .select_only()
                .column(findings::Column::Subject)
                .column(findings::Column::ConcludedByKind)
                .column(findings::Column::ConcludedByIdentity)
                .distinct();
            match &unlimited.subject {
                Some(Some(subject)) => query = query.filter(findings::Column::Subject.eq(subject)),
                Some(None) => query = query.filter(findings::Column::Subject.is_null()),
                None => {}
            }
            if let Some(concluded_by) = &unlimited.concluded_by {
                query = match concluded_by.split_once(':') {
                    Some((kind, identity)) => query
                        .filter(findings::Column::ConcludedByKind.eq(kind))
                        .filter(findings::Column::ConcludedByIdentity.eq(identity)),
                    None => query.filter(findings::Column::ConcludedByIdentity.eq(concluded_by)),
                };
            }
            let mut groups = query
                .into_tuple::<(Option<String>, String, String)>()
                .all(db)
                .await
                .context("reading findings groups")?
                .into_iter()
                .map(|(subject, kind, identity)| FindingsGroup {
                    subject,
                    kind,
                    identity,
                })
                .collect::<Vec<_>>();
            groups.sort();
            Ok(groups)
        })
    }

    pub fn exclusions_checked<'a>(
        &'a self,
        subject: &'a str,
        covered: &'a str,
    ) -> futures::future::BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            if !self.path().exists() {
                return Ok(false);
            }
            let lock = evidence_database_lock(self.path());
            let _guard = lock.lock().await;
            let db = self.database().await?;
            Ok(
                exclusion_checks::Entity::find_by_id((subject.to_string(), covered.to_string()))
                    .one(db)
                    .await
                    .context("reading exclusion checks")?
                    .is_some(),
            )
        })
    }

    pub fn record_exclusions_checked<'a>(
        &'a self,
        subject: &'a str,
        covered: &'a str,
        checked_at_unix_ms: i64,
    ) -> futures::future::BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let lock = evidence_database_lock(self.path());
            let _guard = lock.lock().await;
            let db = self.database().await?;
            exclusion_checks::Entity::insert(exclusion_checks::ActiveModel {
                subject: Set(subject.to_string()),
                covered: Set(covered.to_string()),
                checked_at_unix_ms: Set(checked_at_unix_ms),
            })
            .on_conflict(
                OnConflict::columns([
                    exclusion_checks::Column::Subject,
                    exclusion_checks::Column::Covered,
                ])
                .do_nothing()
                .to_owned(),
            )
            .do_nothing()
            .exec(db)
            .await
            .context("writing exclusion check")?;
            Ok(())
        })
    }
}

fn active_model(record: &FindingsRecord) -> Result<findings::ActiveModel> {
    Ok(findings::ActiveModel {
        id: Set(record.id.clone()),
        record_type: Set(record.record_type.clone()),
        subject: Set(record.subject.clone()),
        status: Set(record.status.as_str().to_string()),
        concluded_by_kind: Set(record.concluded_by.kind.as_str().to_string()),
        concluded_by_identity: Set(record.concluded_by.identity.clone()),
        recorded_by: Set(record.recorded_by.as_str().to_string()),
        revision: Set(record.revision.clone()),
        content_digest: Set(record.content_digest.clone()),
        imported_from: Set(record.imported_from.clone()),
        body_json: Set(serde_json::to_string(record).context("serializing findings record")?),
        created_at_unix_ms: Set(record.created_at_unix_ms),
    })
}
