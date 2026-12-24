use rustler::{Atom, Encoder, Env, NifException, Term};
use struo::{BuildFailure, Error};

/// An error that reaches Erlang as a `Struo.Error`.
#[derive(Default)]
pub(crate) struct Failure {
    kind: &'static str,
    message: String,
    /// What is wrong with a graph, when that caused the error.
    graph: Option<Box<BuildFailure>>,
}

#[derive(NifException)]
#[module = "Struo.Error"]
struct ErrorTerm {
    kind: Atom,
    message: String,
    code: Option<String>,
    target: Option<String>,
    attribute: Option<String>,
    repairs: Vec<String>,
}

impl Failure {
    pub(crate) fn panicked(payload: &(dyn std::any::Any + Send)) -> Self {
        let detail = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("no message");
        Self {
            kind: "internal",
            message: format!("Struo failed internally: {detail}"),
            ..Self::default()
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self {
            kind: "invalid_argument",
            message: message.into(),
            ..Self::default()
        }
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self {
            kind: error.kind_name(),
            message: error.to_string(),
            graph: match error {
                Error::Build(failure) => Some(failure),
                _ => None,
            },
        }
    }
}

impl Encoder for Failure {
    fn encode<'a>(&self, env: Env<'a>) -> Term<'a> {
        let graph = self.graph.as_deref();
        ErrorTerm {
            kind: Atom::from_str(env, self.kind).expect("error kinds are short ASCII names"),
            message: self.message.clone(),
            code: graph.and_then(|graph| graph.code.clone()),
            target: graph.and_then(|graph| graph.target.clone()),
            attribute: graph.and_then(|graph| graph.attribute.clone()),
            repairs: graph.map_or_else(Vec::new, |graph| graph.repairs.clone()),
        }
        .encode(env)
    }
}
