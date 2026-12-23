//! Loops written as functions: `loop(run = fix_issue)`.
//!
//! A run stops whenever a step has to run or a person has to act, often in
//! one process and to continue in another. The function therefore never waits
//! inside Starlark. Each evaluation starts from the top and answers the calls
//! it already knows from the run's record; the first step without a recorded
//! outcome ends the evaluation, the loop runtime runs it, and the next
//! evaluation gets one step further. Starlark is deterministic, so a function
//! given the same outcomes makes the same calls.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::{bail, Context};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use starlark::codemap::FileSpan;
use starlark::environment::{GlobalsBuilder, Module};
use starlark::eval::Evaluator;
use starlark::values::list::UnpackList;
use starlark::values::{OwnedFrozenValue, Value, ValueLike};
use starlark::{starlark_module, ErrorKind, PrintHandler};

use super::environment::{recorder, BUILT_INS_FILE};
use super::{package_path, Reader, Session, MAX_CALL_DEPTH, MAX_HEAP_BYTES, MAX_TICKS};
use crate::error::{Error, Result};
use crate::loops::{Agent, Step};
use crate::STARLARK_BUILD_FILE_NAME;

use value::{Running, StepResult};

/// Calls one run may make, so a loop that never settles ends.
const MAX_CALLS: usize = 1000;

/// What a function called.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum CallKind {
    Step {
        step: Step,
    },
    /// A `granted` condition, and the agents it lets the run use.
    Permission {
        step: Step,
        agents: Vec<Agent>,
    },
    /// Whether the change touches matching paths. Answered while the
    /// function runs.
    Changed {
        globs: Vec<String>,
    },
}

/// One call a function made, as the run records it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub kind: CallKind,
    /// Which call of a step with this name it is, from 1.
    pub number: u32,
    /// Earlier calls whose results the step sees.
    #[serde(default)]
    pub sees: Vec<usize>,
    /// Earlier calls whose reasons the step receives.
    #[serde(default)]
    pub feedback: Vec<usize>,
    /// Whether the function may act without reading this check's result.
    #[serde(default)]
    pub advisory: bool,
}

impl Call {
    #[must_use]
    pub fn step(&self) -> Option<&Step> {
        match &self.kind {
            CallKind::Step { step } | CallKind::Permission { step, .. } => Some(step),
            CallKind::Changed { .. } => None,
        }
    }

    /// Whether the function goes on while the call runs.
    #[must_use]
    pub fn is_check(&self) -> bool {
        matches!(self.step(), Some(Step::Verb { .. } | Step::Review { .. }))
    }

    /// The call's name, unique in its run: the step's name, with the call's
    /// number from its second call on.
    #[must_use]
    pub fn key(&self) -> String {
        let name = self.step().map_or("changed", Step::name);
        if self.number == 1 {
            name.to_owned()
        } else {
            format!("{name}:{}", self.number)
        }
    }
}

/// What a finished call tells the function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallOutcome {
    pub ok: bool,
    /// The commit the outcome is about.
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Json>,
    /// What a person wrote with their answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Why it is not ok, for the step that receives it as feedback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Json>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordedCall {
    pub call: Call,
    /// `None` until the call has finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<CallOutcome>,
}

/// How far an evaluation got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// The recorded calls without an outcome have to finish first.
    Pending,
    Finished,
    Failed(String),
}

/// A `loop` target's function, from the `struo.star` that declares it.
pub struct LoopFunction(OwnedFrozenValue);

impl LoopFunction {
    /// The function of the loop `id`, such as `workflows/fix-issue`.
    pub fn load(root: &Path, id: &str) -> Result<Self> {
        let (package, name) = id.rsplit_once('/').unwrap_or(("", id));
        let mut reader = Reader::Plain;
        let module = Session::new(root, &mut reader).evaluate(STARLARK_BUILD_FILE_NAME, true)?;
        module
            .get(&symbol(package, name))
            .map(Self)
            .map_err(|_| Error::Eval {
                message: format!("no `loop(name = \"{name}\", run = ...)` declares `{id}` here"),
                path: STARLARK_BUILD_FILE_NAME.to_owned(),
            })
    }

    /// Every `.star` file loops come from: the root `struo.star`, and the
    /// ones it loads.
    pub fn files(root: &Path) -> Result<BTreeSet<String>> {
        Ok(super::loaded_files(root, None)?.1)
    }

    /// Evaluates the function against `calls`, and appends the calls it
    /// makes past them. `changed` lists the paths the run changed so far, and
    /// `revision` is its latest commit.
    #[must_use]
    pub fn advance(
        &self,
        inputs: &Json,
        calls: &mut Vec<RecordedCall>,
        changed: &[String],
        revision: &str,
    ) -> Progress {
        let state = Arc::new(Mutex::new(State {
            calls: std::mem::take(calls),
            next: 0,
            waiting: false,
            read: BTreeSet::new(),
            changed: changed.to_vec(),
            revision: revision.to_owned(),
        }));
        let running = Running(state.clone());
        let result = Module::with_temp_heap(|module| {
            let mut eval = Evaluator::new(&module);
            eval.extra = Some(&running);
            eval.set_print_handler(&LogPrints);
            eval.set_max_callstack_size(MAX_CALL_DEPTH)
                .and_then(|()| eval.set_max_tick_count(MAX_TICKS))
                .and_then(|()| eval.set_max_heap_size(MAX_HEAP_BYTES))
                .map_err(|error| error.to_string())?;
            let function = module.heap().access_owned_frozen_value(&self.0);
            let inputs = module.heap().alloc(inputs);
            eval.eval_function(function, &[inputs], &[])
                .map(|_| ())
                .map_err(|error| reason(&error))
        });
        let mut state = lock(&state);
        *calls = std::mem::take(&mut state.calls);
        if state.waiting {
            return Progress::Pending;
        }
        if let Err(reason) = result {
            return Progress::Failed(reason);
        }
        if calls.iter().any(|call| call.outcome.is_none()) {
            return Progress::Pending;
        }
        let failed = unread_checks(calls, &state.read)
            .find(|call| call.outcome.as_ref().is_some_and(|outcome| !outcome.ok));
        match failed {
            Some(call) => Progress::Failed(format!(
                "the function returned without reading `{}`, which did not pass; read its `.ok`, or pass `advisory = True` when it is for information only",
                call.call.key()
            )),
            None => Progress::Finished,
        }
    }
}

/// Why a function failed: its own `fail(...)` as written, and any other
/// error with the line of the project's file that caused it, which may have
/// called a built-in step that found the problem.
fn reason(error: &starlark::Error) -> String {
    let own = |span: &&FileSpan| span.filename() != BUILT_INS_FILE;
    let raised = error.span().filter(own);
    if let (ErrorKind::Fail(reason), Some(_)) = (error.kind(), raised) {
        return reason.to_string().trim().to_owned();
    }
    let calls = error.call_stack().frames.iter().rev();
    let place = raised.or_else(|| calls.filter_map(|frame| frame.location.as_ref()).find(own));
    let message = match error.kind() {
        ErrorKind::Fail(reason) => reason.to_string(),
        _ => error.without_diagnostic().to_string(),
    };
    let message = message.trim();
    place.map_or_else(
        || message.to_owned(),
        |span| {
            let line = span.resolve_span().begin.line + 1;
            format!("{}:{line}: {message}", span.filename())
        },
    )
}

/// The module variable that holds a loop's function. The space keeps it
/// apart from every name a file can define.
fn symbol(package: &str, name: &str) -> String {
    format!("loop {}", package_path(package, name))
}

/// What the function knows and does during one evaluation.
#[derive(Debug)]
pub(super) struct State {
    calls: Vec<RecordedCall>,
    /// The index of the next call the function makes.
    next: usize,
    /// The function needs an outcome the run does not have yet, so whatever
    /// it did after that point does not count.
    waiting: bool,
    read: BTreeSet<usize>,
    changed: Vec<String>,
    revision: String,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Checks of the latest commit whose result the function never read.
fn unread_checks<'a>(
    calls: &'a [RecordedCall],
    read: &'a BTreeSet<usize>,
) -> impl Iterator<Item = &'a RecordedCall> {
    let latest = calls
        .iter()
        .rev()
        .filter(|call| matches!(call.call.step(), Some(Step::Edit { .. })))
        .find_map(|call| call.outcome.as_ref())
        .map(|outcome| outcome.revision.as_str());
    calls.iter().enumerate().filter_map(move |(index, call)| {
        let outcome = call.outcome.as_ref()?;
        (call.call.is_check()
            && !call.call.advisory
            && !read.contains(&index)
            && latest.is_none_or(|latest| outcome.revision == latest))
        .then_some(call)
    })
}

impl State {
    fn wait<T>(&mut self) -> anyhow::Result<T> {
        self.waiting = true;
        bail!("the loop waits for a step")
    }

    /// Makes the function's next call and returns its index, or stops the
    /// evaluation when the function cannot go on without an outcome.
    fn call(
        &mut self,
        kind: CallKind,
        sees: Vec<usize>,
        feedback: Vec<usize>,
        advisory: bool,
    ) -> anyhow::Result<usize> {
        if self.waiting {
            return self.wait();
        }
        let mut call = Call {
            kind,
            number: 1,
            sees,
            feedback,
            advisory,
        };
        let before = &self.calls[..self.next];
        let runs_beside_checks = call.is_check() || call.step().is_none();
        let unfinished = |index: &usize| before[*index].outcome.is_none();
        if call.sees.iter().chain(&call.feedback).any(unfinished)
            || (!runs_beside_checks && (0..before.len()).any(|index| unfinished(&index)))
        {
            return self.wait();
        }
        if let Some(step) = call.step() {
            check_name(step.name())?;
            let name = step.name().to_owned();
            if matches!(step, Step::Action { .. }) {
                if let Some(unread) = unread_checks(before, &self.read).next() {
                    let check = unread.call.key();
                    bail!("`{name}` runs before the function read the result of `{check}`; check its `.ok` first, or pass `advisory = True` to `{check}` when it is for information only");
                }
            }
            let earlier = before
                .iter()
                .filter(|call| call.call.step().is_some_and(|step| step.name() == name))
                .count();
            call.number = u32::try_from(earlier + 1).context("too many calls")?;
        }
        if matches!(call.step(), Some(Step::AskPerson { .. })) {
            // A person who sees a check's result judges it.
            self.read.extend(&call.sees);
        }
        let index = self.next;
        if let Some(recorded) = self.calls.get(index) {
            if recorded.call != call {
                bail!(
                    "the run recorded `{}` as call {}, but the function now makes `{}` there, so it cannot continue; start a new run",
                    recorded.call.key(),
                    index + 1,
                    call.key()
                );
            }
        } else {
            if index >= MAX_CALLS {
                bail!("the function made {MAX_CALLS} calls without finishing; bound its loops");
            }
            let outcome = match &call.kind {
                CallKind::Changed { globs } => Some(CallOutcome {
                    ok: matches_any(globs, &self.changed)?,
                    revision: self.revision.clone(),
                    output: None,
                    note: None,
                    reason: None,
                }),
                _ => None,
            };
            self.calls.push(RecordedCall { call, outcome });
        }
        self.next += 1;
        if !runs_beside_checks && self.calls[index].outcome.is_none() {
            return self.wait();
        }
        Ok(index)
    }
}

/// Refuses names that read as another step's later call.
fn check_name(name: &str) -> anyhow::Result<()> {
    if name.is_empty() {
        bail!("a step needs a non-empty name");
    }
    if name.rsplit_once(':').is_some_and(|(_, number)| {
        !number.is_empty() && number.chars().all(|digit| digit.is_ascii_digit())
    }) {
        bail!("the step name `{name}` ends in `:` and a number, which Struo uses to tell calls of one step apart; use `-` instead");
    }
    Ok(())
}

fn matches_any(globs: &[String], paths: &[String]) -> anyhow::Result<bool> {
    let patterns = globs
        .iter()
        .map(|glob| {
            ::glob::Pattern::new(glob).with_context(|| format!("`{glob}` is not a valid glob"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(paths
        .iter()
        .any(|path| patterns.iter().any(|pattern| pattern.matches(path))))
}

/// The calls behind `value`, one result or a list of them, for `argument`.
fn results(value: Value<'_>, argument: &str) -> anyhow::Result<Vec<usize>> {
    let values = match starlark::values::list::ListRef::from_value(value) {
        Some(list) => list.iter().collect(),
        None => vec![value],
    };
    values
        .into_iter()
        .filter(|value| !value.is_none())
        .map(|value| {
            value
                .downcast_ref::<StepResult>()
                .map(|result| result.index)
                .with_context(|| {
                    format!("`{argument}` takes what a step returned, such as `{argument} = [tests]` after `tests = test([\"app\"])`, got `{value}`")
                })
        })
        .collect()
}

/// The run a function is evaluated for, or `None` while a file loads.
fn running<'a>(eval: &Evaluator<'_, 'a, '_>) -> Option<&'a Running> {
    eval.extra.and_then(|extra| extra.downcast_ref::<Running>())
}

fn state<'a>(eval: &Evaluator<'_, 'a, '_>) -> anyhow::Result<&'a Arc<Mutex<State>>> {
    running(eval)
        .map(|running| &running.0)
        .context("this runs a step, so call it inside the function that `loop(run = ...)` names")
}

#[starlark_module]
pub(super) fn globals(builder: &mut GlobalsBuilder) {
    fn _struo_loop_running<'v>(eval: &mut Evaluator<'v, '_, '_>) -> anyhow::Result<bool> {
        if running(eval).is_some() {
            return Ok(true);
        }
        recorder(eval)?;
        Ok(false)
    }

    /// Keeps a loop's function with the file that declares it, and returns
    /// the text the target's `run` attribute holds.
    fn _struo_loop_function<'v>(
        name: &str,
        function: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<String> {
        if function.get_type() != "function" {
            bail!("loop(run = ...) takes a function, such as `run = fix_issue` without parentheses, got `{function}`");
        }
        let symbol = symbol(&recorder(eval)?.0.borrow().package, name);
        eval.module().set(&symbol, function);
        let shown = function.to_string();
        Ok(shown.rsplit('.').next().unwrap_or(&shown).to_owned())
    }

    fn _struo_loop_step<'v>(
        step: Value<'v>,
        sees: Value<'v>,
        feedback: Value<'v>,
        advisory: bool,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<StepResult> {
        let state = state(eval)?;
        let step: Step =
            serde_json::from_value(step.to_json_value()?).context("this step is not valid")?;
        let name = step.name().to_owned();
        let index = lock(state).call(
            CallKind::Step { step },
            results(sees, "sees")?,
            results(feedback, "feedback")?,
            advisory,
        )?;
        Ok(StepResult {
            index,
            name,
            state: state.clone(),
        })
    }

    fn _struo_loop_permission<'v>(
        step: Value<'v>,
        agents: Value<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<StepResult> {
        let state = state(eval)?;
        let step: Step =
            serde_json::from_value(step.to_json_value()?).context("this step is not valid")?;
        let name = step.name().to_owned();
        let agents = serde_json::from_value(agents.to_json_value()?)
            .context("`agents` takes agents such as `amp(prompt = \"prompts/write.md\")`")?;
        let kind = CallKind::Permission { step, agents };
        let index = lock(state).call(kind, Vec::new(), Vec::new(), false)?;
        Ok(StepResult {
            index,
            name,
            state: state.clone(),
        })
    }

    fn _struo_loop_changed<'v>(
        globs: UnpackList<String>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> anyhow::Result<bool> {
        let mut state = lock(state(eval)?);
        let kind = CallKind::Changed { globs: globs.items };
        let index = state.call(kind, Vec::new(), Vec::new(), false)?;
        Ok(state.calls[index]
            .outcome
            .as_ref()
            .is_some_and(|outcome| outcome.ok))
    }
}

/// A function is evaluated once per step, so `print` goes to the log rather
/// than repeating on the terminal.
struct LogPrints;

impl PrintHandler for LogPrints {
    fn println(&self, text: &str) -> starlark::Result<()> {
        tracing::info!(text, "loop function print");
        Ok(())
    }
}

// The derives and `starlark_simple_value!` expand to the `unsafe impl`s that
// register a Starlark value type; nothing here is hand-written unsafe code.
#[allow(unsafe_code)]
mod value {
    use std::fmt;
    use std::sync::{Arc, Mutex};

    use allocative::Allocative;
    use starlark::starlark_simple_value;
    use starlark::values::{
        starlark_value, Heap, NoSerialize, ProvidesStaticType, StarlarkPagablePanic, StarlarkValue,
        Value,
    };

    use super::State;

    #[derive(ProvidesStaticType)]
    pub(in super::super) struct Running(pub(super) Arc<Mutex<State>>);

    const ATTRIBUTES: [&str; 3] = ["ok", "output", "note"];

    /// What a step returns inside a loop function.
    #[derive(Debug, Clone, ProvidesStaticType, NoSerialize, Allocative, StarlarkPagablePanic)]
    pub(in super::super) struct StepResult {
        pub(super) index: usize,
        pub(super) name: String,
        #[allocative(skip)]
        pub(super) state: Arc<Mutex<State>>,
    }

    starlark_simple_value!(StepResult);

    impl fmt::Display for StepResult {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "<result of {}>", self.name)
        }
    }

    #[starlark_value(type = "step_result")]
    impl<'v> StarlarkValue<'v> for StepResult {
        /// Without an outcome this returns no value, which ends the
        /// evaluation, and `waiting` tells the caller why.
        fn get_attr(&self, attribute: &str, heap: Heap<'v>) -> Option<Value<'v>> {
            if !ATTRIBUTES.contains(&attribute) {
                return None;
            }
            let mut state = super::lock(&self.state);
            state.read.insert(self.index);
            let Some(outcome) = state.calls[self.index].outcome.clone() else {
                state.waiting = true;
                return None;
            };
            Some(match attribute {
                "ok" => Value::new_bool(outcome.ok),
                "output" => outcome
                    .output
                    .map_or(Value::new_none(), |output| heap.alloc(output)),
                _ => outcome
                    .note
                    .map_or(Value::new_none(), |note| heap.alloc(note)),
            })
        }

        fn has_attr(&self, attribute: &str, _heap: Heap<'v>) -> bool {
            ATTRIBUTES.contains(&attribute)
        }

        fn dir_attr(&self) -> Vec<String> {
            ATTRIBUTES.map(str::to_owned).to_vec()
        }
    }
}
