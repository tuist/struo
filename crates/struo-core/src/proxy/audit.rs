use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::policy::ProxyBudgets;
use crate::Attribution;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyRequestKind {
    Upstream,
    Tunnel,
}

/// One request through the proxy. Holds no credential or body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProxyAuditRecord {
    pub attribution: Attribution,
    pub at_unix_ms: u64,
    pub kind: ProxyRequestKind,
    /// The upstream name, or `host:port` for a tunnel.
    pub target: String,
    pub method: Option<String>,
    /// The path after the upstream's base URL, without the query.
    pub path: Option<String>,
    pub status: Option<u16>,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    /// Why the proxy refused or ended the request, with the repair when there
    /// is one.
    pub refused: Option<String>,
}

impl ProxyAuditRecord {
    pub(super) fn new(kind: ProxyRequestKind, target: String) -> Self {
        Self {
            attribution: Attribution::default(),
            at_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| {
                    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
                }),
            kind,
            target,
            method: None,
            path: None,
            status: None,
            bytes_sent: 0,
            bytes_received: 0,
            refused: None,
        }
    }
}

#[derive(Default)]
struct Usage {
    requests: u64,
    sent: u64,
    received: u64,
    exceeded: Option<String>,
}

/// The step's budgets, usage, and audit log, shared by every connection.
pub(super) struct Ledger {
    budgets: ProxyBudgets,
    attribution: Attribution,
    started: Instant,
    usage: Mutex<Usage>,
    records: Mutex<Records>,
}

#[derive(Default)]
struct Records {
    kept: Vec<ProxyAuditRecord>,
    without_token: u64,
}

impl Ledger {
    pub(super) fn new(budgets: ProxyBudgets, attribution: Attribution) -> Self {
        Self {
            budgets,
            attribution,
            started: Instant::now(),
            usage: Mutex::default(),
            records: Mutex::default(),
        }
    }

    pub(super) fn deadline(&self) -> tokio::time::Instant {
        tokio::time::Instant::from_std(self.started + self.budgets.wall_time)
    }

    fn charge(
        &self,
        update: impl FnOnce(&mut Usage, &ProxyBudgets) -> Option<String>,
    ) -> Result<(), String> {
        let mut usage = self.usage.lock().expect("proxy usage lock");
        if let Some(reason) = &usage.exceeded {
            return Err(reason.clone());
        }
        if let Some(reason) = update(&mut usage, &self.budgets) {
            usage.exceeded = Some(reason.clone());
            return Err(reason);
        }
        Ok(())
    }

    /// Fails the step because its network time ran out, and returns why.
    pub(super) fn time_up(&self) -> String {
        let reason = format!(
            "the step's network time of {} seconds is used up",
            self.budgets.wall_time.as_secs_f64()
        );
        let mut usage = self.usage.lock().expect("proxy usage lock");
        usage.exceeded.get_or_insert(reason).clone()
    }

    /// Counts a request, refused ones included, against the step's budget.
    pub(super) fn admit_request(&self) -> Result<(), String> {
        if self.started.elapsed() >= self.budgets.wall_time {
            return Err(self.time_up());
        }
        self.charge(|usage, budgets| {
            usage.requests += 1;
            (usage.requests > budgets.max_requests).then(|| {
                format!(
                    "the step's budget of {} requests is used up",
                    budgets.max_requests
                )
            })
        })
    }

    pub(super) fn add_sent(&self, bytes: u64) -> Result<(), String> {
        self.charge(|usage, budgets| {
            usage.sent = usage.sent.saturating_add(bytes);
            (usage.sent > budgets.max_bytes_sent).then(|| {
                format!(
                    "the step's budget of {} bytes sent is used up",
                    budgets.max_bytes_sent
                )
            })
        })
    }

    pub(super) fn add_received(&self, bytes: u64) -> Result<(), String> {
        self.charge(|usage, budgets| {
            usage.received = usage.received.saturating_add(bytes);
            (usage.received > budgets.max_bytes_received).then(|| {
                format!(
                    "the step's budget of {} bytes received is used up",
                    budgets.max_bytes_received
                )
            })
        })
    }

    pub(super) fn exceeded(&self) -> Option<String> {
        self.usage
            .lock()
            .expect("proxy usage lock")
            .exceeded
            .clone()
    }

    /// Appends `record` and returns its index for [`Ledger::update`]. Fields
    /// the sandbox chose are shortened, and refusals past the request budget
    /// are dropped, so the log stays bounded. Requests without the step's
    /// token have their own small allowance, so they can't use up the room
    /// that forwarded requests need.
    pub(super) fn record(&self, mut record: ProxyAuditRecord) -> usize {
        let without_token = record.status == Some(407);
        for field in [
            Some(&mut record.target),
            record.path.as_mut(),
            record.refused.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            shorten(field);
        }
        let mut records = self.records.lock().expect("proxy audit lock");
        let limit = self.budgets.max_requests.saturating_add(2 * EXTRA_RECORDS);
        if records.kept.len() as u64 >= limit
            || (without_token && records.without_token >= EXTRA_RECORDS)
        {
            return usize::MAX;
        }
        records.without_token += u64::from(without_token);
        record.attribution = self.attribution.clone();
        records.kept.push(record);
        records.kept.len() - 1
    }

    pub(super) fn update(&self, index: usize, change: impl FnOnce(&mut ProxyAuditRecord)) {
        if let Some(record) = self
            .records
            .lock()
            .expect("proxy audit lock")
            .kept
            .get_mut(index)
        {
            change(record);
        }
    }

    pub(super) fn records(&self) -> Vec<ProxyAuditRecord> {
        self.records.lock().expect("proxy audit lock").kept.clone()
    }
}

/// Requests without the step's token that the log keeps, and refusals past
/// the request budget.
const EXTRA_RECORDS: u64 = 64;
const MAX_FIELD: usize = 512;

fn shorten(field: &mut String) {
    if field.len() > MAX_FIELD {
        let mut end = MAX_FIELD;
        while !field.is_char_boundary(end) {
            end -= 1;
        }
        field.truncate(end);
        field.push('…');
    }
}
