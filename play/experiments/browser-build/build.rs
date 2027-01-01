use std::{env, fs, path::PathBuf};

fn main() {
    // Try a local task driver without changing the native runner or its Send bound.
    let source = "../../../crates/struo-core/src/plan/scheduler.rs";
    println!("cargo:rerun-if-changed={source}");
    let scheduler = fs::read_to_string(source)
        .unwrap()
        .replace("use tokio::task::JoinSet;", "use super::JoinSet;")
        .replace("%error", "?error")
        .replace("+ Send + 'static", "+ 'static");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("scheduler.rs"),
        scheduler,
    )
    .unwrap();
}
