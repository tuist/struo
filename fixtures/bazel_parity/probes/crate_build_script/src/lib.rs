pub fn greeting() -> &'static str {
    env!("GREETING")
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_build_script_env() {
        assert_eq!(super::greeting(), "hi");
    }
}
