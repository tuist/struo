//! Erlang native functions behind the Struo Elixir package.
//!
//! Every function that touches storage or a network starts an operation on
//! this library's own threads and returns at once, so it never holds an Erlang
//! scheduler. The calling process receives the outcome as a message.

mod cache;
mod compute;
mod error;
mod graph;
mod operation;
mod term;

rustler::init!("Elixir.Struo.Native");
