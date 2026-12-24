use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use struo_core::{Error, OrchestratorOutput};

use super::*;
use crate::cli::Format;

/// What the fake provider's machines hold and what was asked of them.
#[derive(Default)]
struct Provider {
    created: usize,
    deleted: Vec<String>,
    gone: Vec<String>,
    refuse_uploads: bool,
    /// Files each command's archive carried.
    sent: Vec<usize>,
}

struct Fake {
    provider: Arc<Mutex<Provider>>,
    root: PathBuf,
}

struct Machine {
    id: String,
    provider: Arc<Mutex<Provider>>,
    root: PathBuf,
}

fn unavailable() -> Error {
    Error::RemoteProviderStatus {
        provider: "fake".into(),
        status: 503,
    }
}

impl Machine {
    fn refused(&self) -> bool {
        let provider = self.provider.lock().unwrap();
        provider.refuse_uploads || provider.gone.contains(&self.id)
    }
}

impl Orchestrators for Fake {
    fn create(&self) -> BoxFuture<'_, Result<Box<dyn Orchestrator>>> {
        let id = {
            let mut provider = self.provider.lock().unwrap();
            provider.created += 1;
            format!("machine-{}", provider.created)
        };
        Box::pin(async move { self.attach(&id) })
    }

    fn attach(&self, id: &str) -> Result<Box<dyn Orchestrator>> {
        Ok(Box::new(Machine {
            id: id.to_owned(),
            provider: self.provider.clone(),
            root: self.root.join(id),
        }))
    }
}

impl Orchestrator for Machine {
    fn id(&self) -> &str {
        &self.id
    }

    /// Update the machine's copy as Struo does there. The command itself
    /// does not run; `follow` reports that it succeeded.
    fn start<'a>(
        &'a self,
        command: &'a OrchestratorCommand,
    ) -> BoxFuture<'a, struo_core::Result<String>> {
        Box::pin(async move {
            if self.refused() {
                return Err(unavailable());
            }
            let bytes = STANDARD.decode(&command.env[INLINE_ARCHIVE]).unwrap();
            let members = tar::Archive::new(zstd::Decoder::new(bytes.as_slice()).unwrap())
                .entries()
                .unwrap()
                .count();
            self.provider.lock().unwrap().sent.push(members - 1);
            let copy = self.root.join("worktree");
            let state = self.root.join("held.json");
            std::fs::create_dir_all(&self.root).unwrap();
            let applied = worktree::apply(bytes.as_slice(), &copy, &state).unwrap();
            assert_eq!(applied, worktree::Applied::Yes);
            Ok("command".to_owned())
        })
    }

    fn follow<'a>(
        &'a self,
        _: &'a str,
        _: OrchestratorOutput<'a>,
    ) -> BoxFuture<'a, struo_core::Result<OrchestratorExit>> {
        Box::pin(async { Ok(OrchestratorExit::Code(0)) })
    }

    fn cancel<'a>(&'a self, _: &'a str) -> BoxFuture<'a, struo_core::Result<()>> {
        Box::pin(async { Ok(()) })
    }

    fn upload<'a>(&'a self, _: &'a Path, _: &'a str) -> BoxFuture<'a, struo_core::Result<()>> {
        Box::pin(async {
            if self.refused() {
                Err(unavailable())
            } else {
                Ok(())
            }
        })
    }

    fn download<'a>(&'a self, _: &'a str, _: &'a Path) -> BoxFuture<'a, struo_core::Result<()>> {
        Box::pin(async { Err(unavailable()) })
    }

    fn is_gone(&self) -> BoxFuture<'_, struo_core::Result<bool>> {
        let gone = self.provider.lock().unwrap().gone.contains(&self.id);
        Box::pin(async move { Ok(gone) })
    }

    fn delete(&self) -> BoxFuture<'_, struo_core::Result<()>> {
        let mut provider = self.provider.lock().unwrap();
        provider.deleted.push(self.id.clone());
        Box::pin(async { Ok(()) })
    }
}

struct Setup {
    _root: tempfile::TempDir,
    workspace: PathBuf,
    memory: PathBuf,
    fake: Fake,
}

impl Setup {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let workspace = root.path().join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let status = std::process::Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&workspace)
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::write(workspace.join("a"), "1").unwrap();
        std::fs::write(workspace.join("b"), "1").unwrap();
        Self {
            memory: root.path().join("state/orchestrator.json"),
            fake: Fake {
                provider: Arc::default(),
                root: root.path().join("machines"),
            },
            workspace,
            _root: root,
        }
    }

    /// Run a command that succeeds, or fail with why it could not run.
    async fn run(&self) -> Result<()> {
        let args = OrchestratedArgs {
            argv: vec!["true".to_owned()],
            env: Vec::new(),
            send: Vec::new(),
            copy_back: Vec::new(),
            outputs: false,
            delete: false,
        };
        let code = Session {
            workspace: &self.workspace,
            orchestrators: &self.fake,
            output: Output::new(Format::Human, true),
            memory: self.memory.clone(),
            builds: self.fake.root.join("builds"),
        }
        .take_turn(&args, &mut None)
        .await?;
        assert_eq!(code, ExitCode::SUCCESS);
        Ok(())
    }

    fn copied(&self, machine: &str, path: &str) -> String {
        let copy = self.fake.root.join(machine).join("worktree");
        std::fs::read_to_string(copy.join(path)).unwrap()
    }
}

#[tokio::test]
async fn the_next_run_reuses_the_machine_until_the_provider_says_it_is_gone() {
    let setup = Setup::new();
    setup.run().await.unwrap();
    std::fs::write(setup.workspace.join("a"), "2").unwrap();
    setup.run().await.unwrap();
    {
        let mut provider = setup.fake.provider.lock().unwrap();
        assert_eq!(
            (provider.created, provider.sent.as_slice()),
            (1, &[2, 1][..])
        );
        provider.gone.push("machine-1".to_owned());
    }
    assert_eq!(setup.copied("machine-1", "a"), "2");

    setup.run().await.unwrap();
    let provider = setup.fake.provider.lock().unwrap();
    assert_eq!(
        (provider.created, provider.sent.as_slice()),
        (2, &[2, 1, 2][..])
    );
    assert_eq!(setup.copied("machine-2", "a"), "2");
}

#[tokio::test]
async fn a_new_machine_that_cannot_be_set_up_is_deleted_and_a_known_one_is_kept() {
    let setup = Setup::new();
    setup.fake.provider.lock().unwrap().refuse_uploads = true;
    assert!(setup.run().await.is_err());
    assert_eq!(setup.fake.provider.lock().unwrap().deleted, ["machine-1"]);
    assert!(!setup.memory.exists());

    setup.fake.provider.lock().unwrap().refuse_uploads = false;
    setup.run().await.unwrap();
    setup.fake.provider.lock().unwrap().refuse_uploads = true;
    // An outage is not proof that the machine is gone.
    assert!(setup.run().await.is_err());
    setup.fake.provider.lock().unwrap().refuse_uploads = false;
    setup.run().await.unwrap();
    let provider = setup.fake.provider.lock().unwrap();
    assert_eq!(provider.created, 2);
    assert_eq!(provider.deleted, ["machine-1"]);
}
