extern "C" {
    fn answer() -> i32;
}

/// A greeting that includes the answer computed by the C library.
pub fn greeting(name: &str) -> String {
    // SAFETY: `answer` takes no arguments and returns a plain integer.
    let answer = unsafe { answer() };
    let mode = if cfg!(feature = "release") { "release" } else { "debug" };
    format!("Hello, {name}! The answer is {answer} ({mode}).")
}
