//! `struo query evidence --at`, `--stale`, and `--all` for findings records.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;
use struo_core::evidence_findings::{
    About, Exclusion, FindingsFilter, FindingsGroup, FindingsRecord, Freshness, FreshnessCheck,
    Repository,
};
use struo_core::EvidenceStore;

/// How many records of one subject and reviewer a query reads before it
/// gives up looking for a fresh one.
pub const GROUP_SCAN_CAP: u64 = 200;

#[derive(Debug, Clone, Default)]
pub struct FindingsQuery {
    pub subject: Option<String>,
    pub status: Option<String>,
    pub concluded_by: Option<String>,
    pub at: Option<String>,
    pub stale: bool,
    pub all: bool,
    pub limit: usize,
    /// Whether a successful exclusion check is stored for later queries.
    /// Read-only callers such as MCP tools leave it off.
    pub remember_checks: bool,
}

#[derive(Debug, Serialize)]
pub struct RecordView {
    #[serde(flatten)]
    pub record: FindingsRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub freshness: Option<Freshness>,
    /// Set when this checkout cannot confirm the coverage an imported record
    /// claims, because its revision is missing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub about_reported: bool,
    /// Set when an imported record's exclusions have not been checked
    /// against this checkout's graph.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exclusions_reported: bool,
}

#[derive(Debug, Serialize)]
pub struct GroupView {
    pub subject: Option<String>,
    pub concluded_by: String,
    #[serde(flatten)]
    pub freshness: Freshness,
    pub representative: RecordView,
    /// The newer record whose freshness Struo could not establish.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newer_unverified: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct GroupsReport {
    pub schema: &'static str,
    pub at: Option<String>,
    pub groups_total: usize,
    pub groups: Vec<GroupView>,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct RecordsReport {
    pub schema: &'static str,
    pub at: Option<String>,
    pub records: Vec<RecordView>,
}

pub enum FindingsAnswer {
    Groups(GroupsReport),
    Records(RecordsReport),
}

impl FindingsAnswer {
    pub fn to_value(&self) -> Result<serde_json::Value> {
        Ok(match self {
            Self::Groups(report) => serde_json::to_value(report)?,
            Self::Records(report) => serde_json::to_value(report)?,
        })
    }
}

pub async fn query(workspace: &Path, request: FindingsQuery) -> Result<FindingsAnswer> {
    let store = EvidenceStore::open_workspace(workspace);
    let filter = FindingsFilter {
        subject: request.subject.clone().map(Some),
        status: request.status.clone(),
        concluded_by: request.concluded_by.clone(),
        ..FindingsFilter::default()
    };
    let at = if request.stale && request.at.is_none() {
        Some("HEAD".to_string())
    } else {
        request.at.clone()
    };
    let Some(at) = at else {
        let records = store
            .load_findings(&FindingsFilter {
                limit: Some(request.limit as u64),
                ..filter
            })
            .await?;
        return Ok(FindingsAnswer::Records(RecordsReport {
            schema: "struo.evidence_findings_query.v1",
            at: None,
            records: records
                .into_iter()
                .map(|record| RecordView {
                    exclusions_reported: exclusions_reported(&record),
                    record,
                    freshness: None,
                    about_reported: false,
                })
                .collect(),
        }));
    };
    let repository = Repository::open(workspace)?;
    let mut checker = Checker::new(workspace, &repository, &store, &at, request.remember_checks)?;
    let at_commit = checker.check.query_commit().map(str::to_string);
    if request.all {
        let records = store
            .load_findings(&FindingsFilter {
                limit: Some(request.limit as u64),
                ..filter
            })
            .await?;
        let mut views = Vec::with_capacity(records.len());
        for record in records {
            let mut view = checker.view(record).await?;
            checker.list_changes(&mut view)?;
            views.push(view);
        }
        return Ok(FindingsAnswer::Records(RecordsReport {
            schema: "struo.evidence_findings_query.v1",
            at: at_commit,
            records: views,
        }));
    }
    // Status describes a group's representative, so it filters after
    // grouping rather than in SQL.
    let groups = store
        .findings_groups(&FindingsFilter {
            status: None,
            ..filter
        })
        .await?;
    let mut views = Vec::new();
    let mut groups_total = 0;
    for group in groups {
        let Some(view) = checker.group(&group).await? else {
            continue;
        };
        if request.stale && matches!(view.freshness, Freshness::Fresh) {
            continue;
        }
        if request
            .status
            .as_deref()
            .is_some_and(|status| status != view.representative.record.status.as_str())
        {
            continue;
        }
        // Only the groups shown keep their records in memory.
        groups_total += 1;
        if views.len() < request.limit {
            views.push(view);
        }
    }
    for view in &mut views {
        checker.list_group_changes(view)?;
    }
    let truncated = groups_total > request.limit;
    Ok(FindingsAnswer::Groups(GroupsReport {
        schema: "struo.evidence_findings_groups.v1",
        at: at_commit,
        groups_total,
        groups: views,
        truncated,
    }))
}

struct Checker<'a> {
    workspace: &'a Path,
    repository: &'a Repository,
    store: &'a EvidenceStore,
    check: FreshnessCheck<'a>,
    remember_checks: bool,
    /// Coverage recomputed at a record's own revision, by revision and
    /// exclusions.
    verified_about: HashMap<(String, Vec<Exclusion>), Option<About>>,
    /// Exclusions Struo derives at a clean query `HEAD`, per subject, or why
    /// it could not.
    derived: BTreeMap<String, std::result::Result<Vec<Exclusion>, String>>,
}

impl<'a> Checker<'a> {
    fn new(
        workspace: &'a Path,
        repository: &'a Repository,
        store: &'a EvidenceStore,
        at: &str,
        remember_checks: bool,
    ) -> Result<Self> {
        Ok(Self {
            workspace,
            repository,
            store,
            check: FreshnessCheck::new(repository, at)?,
            remember_checks,
            verified_about: HashMap::new(),
            derived: BTreeMap::new(),
        })
    }

    async fn group(&mut self, group: &FindingsGroup) -> Result<Option<GroupView>> {
        let records = self
            .store
            .load_findings(&FindingsFilter {
                subject: Some(group.subject.clone()),
                concluded_by: Some(format!("{}:{}", group.kind, group.identity)),
                limit: Some(GROUP_SCAN_CAP + 1),
                ..FindingsFilter::default()
            })
            .await?;
        let scanned_all = (records.len() as u64) <= GROUP_SCAN_CAP;
        let records = records
            .into_iter()
            .take(usize::try_from(GROUP_SCAN_CAP).unwrap_or(usize::MAX));
        let mut newest: Option<RecordView> = None;
        let mut newer_unknown: Option<String> = None;
        for record in records {
            let view = self.view(record).await?;
            match &view.freshness {
                Some(Freshness::Fresh) => {
                    let newer_unverified = newer_unknown.clone();
                    let freshness = match &newer_unverified {
                        Some(_) => Freshness::Unknown {
                            reason: "newer_unverified".to_string(),
                        },
                        None => Freshness::Fresh,
                    };
                    return Ok(Some(GroupView {
                        subject: group.subject.clone(),
                        concluded_by: format!("{}:{}", group.kind, group.identity),
                        freshness,
                        representative: view,
                        newer_unverified,
                    }));
                }
                Some(Freshness::Unknown { .. }) if newer_unknown.is_none() => {
                    newer_unknown = Some(view.record.id.clone());
                }
                _ => {}
            }
            if newest.is_none() {
                newest = Some(view);
            }
        }
        let Some(newest) = newest else {
            return Ok(None);
        };
        let freshness = if scanned_all {
            newest.freshness.clone().unwrap_or(Freshness::Unknown {
                reason: "not_checked".to_string(),
            })
        } else {
            Freshness::Unknown {
                reason: "scan_cap".to_string(),
            }
        };
        Ok(Some(GroupView {
            subject: group.subject.clone(),
            concluded_by: format!("{}:{}", group.kind, group.identity),
            freshness,
            representative: newest,
            newer_unverified: None,
        }))
    }

    /// Lists the changed paths of a group that is stale, which it is only
    /// through its representative.
    fn list_group_changes(&self, view: &mut GroupView) -> Result<()> {
        self.list_changes(&mut view.representative)?;
        if let (Freshness::Stale { .. }, Some(listed)) =
            (&view.freshness, &view.representative.freshness)
        {
            view.freshness = listed.clone();
        }
        Ok(())
    }

    fn list_changes(&self, view: &mut RecordView) -> Result<()> {
        if let Some(freshness) = &mut view.freshness {
            self.check
                .list_changes(freshness, &view.record.about, &view.record.revision)?;
        }
        Ok(())
    }

    async fn view(&mut self, record: FindingsRecord) -> Result<RecordView> {
        // An imported record's `about` is the exporter's claim. Struo trusts
        // it only once it recomputes the same `about` at the record's
        // revision; until the revision arrives, `covered` still has to match
        // at the query revision, but a matching `root` alone proves nothing.
        let mut about_reported = false;
        let mut mismatch = false;
        if record.imported_from.is_some() {
            match self.repository.resolve_commit(&record.revision)? {
                None => about_reported = true,
                Some(commit) => {
                    let key = (commit.clone(), record.about.excluded.clone());
                    let recomputed = if let Some(about) = self.verified_about.get(&key) {
                        about.clone()
                    } else {
                        let about = self
                            .repository
                            .recompute_about(&commit, record.about.excluded.clone())?;
                        self.verified_about.insert(key, about.clone());
                        about
                    };
                    match recomputed {
                        Some(about) if about == record.about => {}
                        Some(_) => mismatch = true,
                        None => about_reported = true,
                    }
                }
            }
        }
        let mut freshness = if mismatch {
            Freshness::Unknown {
                reason: "about_mismatch".to_string(),
            }
        } else {
            self.check.freshness(&record.about, !about_reported)?
        };
        let exclusions_reported = exclusions_reported(&record);
        if exclusions_reported && freshness == Freshness::Fresh {
            freshness = self.check_exclusions(&record).await?;
        }
        tracing::debug!(
            id = %record.id,
            freshness = ?freshness,
            about_reported,
            exclusions_reported,
            "checked findings freshness"
        );
        Ok(RecordView {
            record,
            freshness: Some(freshness),
            about_reported,
            exclusions_reported,
        })
    }

    /// An imported record's exclusions count only when they are a subset of
    /// those Struo derives for its subject. The check runs only for a record
    /// that is otherwise fresh, so a stored success always comes from a graph
    /// loaded over exactly the content the record covers.
    async fn check_exclusions(&mut self, record: &FindingsRecord) -> Result<Freshness> {
        let subject = record
            .subject
            .clone()
            .context("a record with exclusions has a subject")?;
        if self
            .store
            .exclusions_checked(&subject, &record.about.covered)
            .await?
        {
            return Ok(Freshness::Fresh);
        }
        let unverified = |detail: &str| Freshness::Unknown {
            reason: format!("exclusions_unverified: {detail}"),
        };
        let head = self.repository.head()?;
        if self.check.query_commit() != Some(head.as_str()) {
            return Ok(unverified("query HEAD from a clean checkout to check them"));
        }
        if !self.derived.contains_key(&subject) {
            let derived = match self.repository.dirty_reason()? {
                Some(reason) => Err(reason),
                None => super::findings::clean_head_exclusions(
                    self.workspace,
                    self.repository,
                    &subject,
                )
                .map(|scope| scope.excluded)
                .map_err(|error| format!("{error:#}")),
            };
            self.derived.insert(subject.clone(), derived);
        }
        match &self.derived[&subject] {
            Err(reason) => Ok(unverified(reason)),
            Ok(derived) => {
                let subset = record
                    .about
                    .excluded
                    .iter()
                    .all(|exclusion| derived.iter().any(|known| known.path == exclusion.path));
                if !subset {
                    return Ok(unverified("they exclude directories this graph does not"));
                }
                if self.remember_checks {
                    self.store
                        .record_exclusions_checked(
                            &subject,
                            &record.about.covered,
                            chrono::Utc::now().timestamp_millis(),
                        )
                        .await?;
                }
                Ok(Freshness::Fresh)
            }
        }
    }
}

pub(super) fn count(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn exclusions_reported(record: &FindingsRecord) -> bool {
    record.imported_from.is_some() && !record.about.excluded.is_empty()
}

pub fn render_human(answer: &FindingsAnswer) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let describe = |freshness: &Option<Freshness>| match freshness {
        None => String::new(),
        Some(Freshness::Fresh) => " fresh".to_string(),
        Some(Freshness::Stale { .. }) => " stale".to_string(),
        Some(Freshness::Unknown { reason }) => format!(" unknown ({reason})"),
    };
    let changed = |freshness: &Freshness, out: &mut String| {
        if let Freshness::Stale { changed } = freshness {
            match changed {
                Some(changed) => {
                    for path in &changed.paths {
                        let _ = writeln!(out, "      changed: {path}");
                    }
                    if changed.more {
                        let _ = writeln!(out, "      changed: (more)");
                    }
                }
                None => {
                    let _ = writeln!(
                        out,
                        "      changed: unknown, the reviewed commit is not in this repository"
                    );
                }
            }
        }
    };
    match answer {
        FindingsAnswer::Records(report) => {
            if report.records.is_empty() {
                return "findings: none\n".to_string();
            }
            out.push_str("findings:\n");
            for view in &report.records {
                let record = &view.record;
                let _ = writeln!(
                    out,
                    "  {} {} ({}) by {} ({}){} at {} id={}",
                    record.subject.as_deref().unwrap_or("(workspace)"),
                    record.status.as_str(),
                    count(record.findings.len(), "finding", "findings"),
                    record.concluded_by.group_key(),
                    provenance(record),
                    describe(&view.freshness),
                    &record.revision[..12.min(record.revision.len())],
                    record.id,
                );
                if let Some(freshness) = &view.freshness {
                    changed(freshness, &mut out);
                }
            }
        }
        FindingsAnswer::Groups(report) => {
            if report.groups.is_empty() {
                let _ = writeln!(
                    out,
                    "reviews: none to report ({} groups)",
                    report.groups_total
                );
                return out;
            }
            out.push_str("reviews:\n");
            for group in &report.groups {
                let record = &group.representative.record;
                let _ = writeln!(
                    out,
                    "  {} by {}{} {} ({}, {}) id={}",
                    group.subject.as_deref().unwrap_or("(workspace)"),
                    group.concluded_by,
                    describe(&Some(group.freshness.clone())),
                    record.status.as_str(),
                    count(record.findings.len(), "finding", "findings"),
                    provenance(record),
                    record.id,
                );
                if let Some(newer) = &group.newer_unverified {
                    let _ = writeln!(out, "      newer review {newer} could not be checked");
                }
                changed(&group.freshness, &mut out);
            }
            if report.truncated {
                let _ = writeln!(
                    out,
                    "warning: showing {} of {} groups; pass --limit to see more",
                    report.groups.len(),
                    report.groups_total
                );
            }
        }
    }
    out
}

/// Who supplied a record, and the import it arrived through.
fn provenance(record: &FindingsRecord) -> String {
    match &record.imported_from {
        Some(from) => format!("{}, imported from {from}", record.recorded_by.as_str()),
        None => record.recorded_by.as_str().to_string(),
    }
}
