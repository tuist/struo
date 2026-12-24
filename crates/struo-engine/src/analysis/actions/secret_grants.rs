//! Hands an action the secrets it declared and records each hand-over.

use std::collections::BTreeMap;
use std::sync::Arc;

use struo_core::{
    AccessSubject, ActionOutputObserver, ActionOutputStream, SecretBroker, SecretGrant, SecretSpec,
};

pub(super) struct SecretObserver<'a> {
    broker: Arc<SecretBroker>,
    /// The action's declarations, by secret name.
    specs: BTreeMap<&'a str, &'a SecretSpec>,
    subject: AccessSubject,
    forward: Option<&'a dyn ActionOutputObserver>,
}

impl<'a> SecretObserver<'a> {
    pub(super) fn new(
        broker: Arc<SecretBroker>,
        secrets: &'a BTreeMap<String, SecretSpec>,
        subject: AccessSubject,
        forward: Option<&'a dyn ActionOutputObserver>,
    ) -> Self {
        Self {
            broker,
            specs: secrets
                .values()
                .map(|spec| (spec.name.as_str(), spec))
                .collect(),
            subject,
            forward,
        }
    }

    /// `text` with every value this run has handed out replaced.
    pub(super) fn redact(&self, text: &str) -> String {
        self.broker.redact(text)
    }
}

impl ActionOutputObserver for SecretObserver<'_> {
    /// The executor redacts the granted values before it reports output,
    /// so this passes it on as is.
    fn observe(&self, stream: ActionOutputStream, bytes: &[u8]) {
        if let Some(forward) = self.forward {
            forward.observe(stream, bytes);
        }
    }

    fn grant_secret<'b>(&'b self, name: &'b str) -> SecretGrant<'b> {
        Box::pin(async move {
            let Some(spec) = self.specs.get(name) else {
                return Err(format!(
                    "the action did not declare secret `{name}`; pass it through run_action(secrets = ...)"
                ));
            };
            self.broker
                .grant(spec, self.subject.clone())
                .await
                .map_err(|error| error.to_string())
        })
    }
}
