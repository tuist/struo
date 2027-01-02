//! Which commands behind a target came from a shared cache instead of running
//! on this machine, to explain a failure that they may have caused.
//!
//! A command that installs a tool outside its outputs leaves nothing on a
//! machine that restores its result, and the target that needs the tool fails
//! with an error that never mentions the cache.

use struo_cas::Digest;
use struo_frontend::GraphTarget;

use super::{DeclaredActionContext, Producers};

/// Most commands a hint names.
const NAMED: usize = 3;

#[derive(Default)]
pub(super) struct Commands {
    /// The target's own action is a command its author wrote.
    user_command: bool,
    /// Restored commands, those furthest from the target first. Holds one more
    /// than a hint names, to tell that there are others.
    targets: Vec<String>,
}

impl Commands {
    fn add(&mut self, target: &str) {
        if self.targets.len() <= NAMED && !self.targets.iter().any(|id| id == target) {
            self.targets.push(target.to_owned());
        }
    }
}

impl Producers {
    /// Start `target` with the restored commands behind its dependencies.
    pub(super) fn follow_restored(&self, target: &GraphTarget, user_command: bool) {
        let mut restored = self.restored();
        let mut commands = Commands {
            user_command,
            ..Commands::default()
        };
        if !restored.is_empty() {
            for dep in target.dependency_ids() {
                for id in restored.get(dep).into_iter().flat_map(|dep| &dep.targets) {
                    commands.add(id);
                }
            }
        }
        if user_command || !commands.targets.is_empty() {
            restored.insert(target.label.id.clone(), commands);
        }
    }

    pub(super) fn note_restored(&self, target: &str) {
        if let Some(commands) = self.restored().get_mut(target) {
            commands.add(target);
        }
    }

    fn runs_user_command(&self, target: &str) -> bool {
        self.restored()
            .get(target)
            .is_some_and(|commands| commands.user_command)
    }

    fn restored_before(&self, target: &str) -> Vec<String> {
        self.restored()
            .get(target)
            .map_or_else(Vec::new, |commands| {
                commands
                    .targets
                    .iter()
                    .filter(|id| *id != target)
                    .cloned()
                    .collect()
            })
    }
}

/// Whether this machine has no result of the user's command under `key`, so a
/// result found for it comes from another one. Ask before looking `key` up: a
/// lookup stores what it finds here, and may answer from the remote tier when
/// the command did run on this machine.
pub(super) async fn unknown_here(context: &DeclaredActionContext<'_>, key: &Digest) -> bool {
    context.cache.has_remote()
        && context.producers.runs_user_command(context.target_id)
        && matches!(
            context.cache.local_tier().get_action_result(key).await,
            Ok(None)
        )
}

/// Add the hint to the failure `message` and to the target's output, which is
/// all that a service showing logs per target has.
pub(super) fn explain(context: &DeclaredActionContext<'_>, message: &mut String) {
    let Some(hint) = hint(&context.producers.restored_before(context.target_id)) else {
        return;
    };
    let hint = format!("\n{hint}\n");
    if let Some(observer) = context.output_observer {
        observer.observe(struo_core::ActionOutputStream::Stderr, hint.as_bytes());
    }
    message.push_str(&hint);
}

fn hint(targets: &[String]) -> Option<String> {
    let mut names = targets
        .iter()
        .take(NAMED)
        .map(|id| format!("`{id}`"))
        .collect::<Vec<_>>();
    if targets.len() > NAMED {
        names.push("others".to_owned());
    }
    let last = names.pop()?;
    let (names, subject) = if names.is_empty() {
        (last, "it")
    } else {
        (format!("{} and {last}", names.join(", ")), "they")
    };
    Some(format!(
        "hint: {names} came from the shared cache, so {subject} did not run on this machine. Anything {subject} wrote outside the declared outputs, such as an installed tool, is missing here."
    ))
}
