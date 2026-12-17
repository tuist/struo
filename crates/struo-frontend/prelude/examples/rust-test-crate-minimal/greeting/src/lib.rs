pub fn greeting(name: &str) -> String {
    format!("{}, {}!", words::salutation(), capitalize(name))
}

fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capitalizes_private_helper() {
        assert_eq!(capitalize("ada"), "Ada");
    }

    #[test]
    fn greets_with_dependency() {
        assert_eq!(greeting("ada"), "hello, Ada!");
    }
}
