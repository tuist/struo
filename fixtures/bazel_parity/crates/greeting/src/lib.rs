extern "C" {
    fn answer() -> i32;
}

fn mode() -> &'static str {
    if cfg!(feature = "release") { "release" } else { "debug" }
}

/// A greeting that includes the answer computed by the C library.
pub fn greeting(name: &str) -> String {
    // SAFETY: `answer` takes no arguments and returns a plain integer.
    let answer = unsafe { answer() };
    format!("Hello, {name}! The answer is {answer} ({}).", mode())
}

#[cfg(test)]
mod tests {
    #[test]
    fn mode_follows_the_release_feature() {
        assert_eq!(super::mode(), "debug");
    }

    #[test]
    fn answer_comes_from_the_c_library() {
        assert!(super::greeting("x").contains("42"));
    }
}
