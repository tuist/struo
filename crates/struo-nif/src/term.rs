use rustler::types::{ListIterator, MapIterator};
use rustler::{Term, TermType};
use serde_json::{Map, Value};

use crate::error::Failure;

/// How many lists and maps a value may be inside of. What reads the value
/// afterwards uses stack for each, and running out of that ends the whole VM.
const MAX_DEPTH: usize = 128;

/// An Erlang term as the JSON value Struo's own types deserialize from. Atoms
/// become strings, apart from `nil`, `true` and `false`.
///
/// Takes time proportional to the term's size, so call it on a dirty scheduler.
/// Those have a small stack, so this keeps its own, and callers deserialize the
/// value on another thread.
pub(crate) fn json(term: Term) -> Result<Value, Failure> {
    let mut open: Vec<Open> = Vec::new();
    let mut value = match Open::new(term)? {
        Some(collection) => {
            open.push(collection);
            None
        }
        None => Some(scalar(term)?),
    };
    while let Some(collection) = open.last_mut() {
        if let Some(value) = value.take() {
            collection.add(value);
        }
        let Some(item) = collection.next()? else {
            value = open.pop().map(Open::finish);
            continue;
        };
        match Open::new(item)? {
            None => value = Some(scalar(item)?),
            Some(_) if open.len() == MAX_DEPTH => {
                return Err(Failure::invalid(format!(
                    "lists and maps are nested more than {MAX_DEPTH} levels deep"
                )))
            }
            Some(collection) => open.push(collection),
        }
    }
    Ok(value.unwrap_or_default())
}

fn unsupported(term: Term) -> Failure {
    Failure::invalid(format!("unsupported value {term:?}"))
}

fn scalar(term: Term) -> Result<Value, Failure> {
    let unsupported = |_| unsupported(term);
    Ok(match term.get_type() {
        TermType::Atom => match term.atom_to_string().map_err(unsupported)?.as_str() {
            "nil" => Value::Null,
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            name => Value::from(name),
        },
        TermType::Binary => Value::from(term.decode::<&str>().map_err(unsupported)?),
        TermType::Integer => Value::from(term.decode::<i64>().map_err(unsupported)?),
        TermType::Float => Value::from(term.decode::<f64>().map_err(unsupported)?),
        _ => return Err(self::unsupported(term)),
    })
}

/// A list or map whose items are being read.
enum Open<'a> {
    List(ListIterator<'a>, Vec<Value>),
    /// With the name of the entry being read.
    Map(Box<MapIterator<'a>>, Map<String, Value>, String),
}

impl<'a> Open<'a> {
    /// `None` when `term` is neither a list nor a map.
    fn new(term: Term<'a>) -> Result<Option<Self>, Failure> {
        Ok(match term.get_type() {
            TermType::List => {
                // Iterating over an improper list panics.
                term.list_length().map_err(|_| unsupported(term))?;
                let items = term.decode().map_err(|_| unsupported(term))?;
                Some(Self::List(items, Vec::new()))
            }
            TermType::Map => {
                let entries = MapIterator::new(term).ok_or_else(|| unsupported(term))?;
                Some(Self::Map(Box::new(entries), Map::new(), String::new()))
            }
            _ => None,
        })
    }

    fn next(&mut self) -> Result<Option<Term<'a>>, Failure> {
        match self {
            Self::List(items, _) => Ok(items.next()),
            Self::Map(entries, _, name) => entries
                .next()
                .map(|(key, value)| match scalar(key)? {
                    Value::String(key) => {
                        *name = key;
                        Ok(value)
                    }
                    _ => Err(unsupported(key)),
                })
                .transpose(),
        }
    }

    fn add(&mut self, value: Value) {
        match self {
            Self::List(_, items) => items.push(value),
            Self::Map(_, entries, name) => {
                entries.insert(std::mem::take(name), value);
            }
        }
    }

    fn finish(self) -> Value {
        match self {
            Self::List(_, items) => Value::Array(items),
            Self::Map(_, entries, _) => Value::Object(entries),
        }
    }
}
