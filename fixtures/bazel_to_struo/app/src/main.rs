use std::io::Read;

extern "C" {
    fn fnv1a_64(data: *const u8, len: usize) -> u64;
}

fn checksum(text: &str) -> u64 {
    // SAFETY: the pointer and length come from one live string slice.
    unsafe { fnv1a_64(text.as_ptr(), text.len()) }
}

fn report(text: &str) -> String {
    let words = textstats::words(text).count();
    let unique = textstats::frequencies(text).len();
    let mut out = format!("words: {words}\nunique: {unique}\n");
    for (word, count) in textstats::top_words(text, 3) {
        #[cfg(feature = "loud")]
        let word = word.to_uppercase();
        out.push_str(&format!("  {count:>3} {word}\n"));
    }
    out.push_str(&format!("fnv1a: {:016x}\n", checksum(text)));
    out
}

fn main() {
    let text = match std::env::args().nth(1) {
        Some(path) => std::fs::read_to_string(&path).expect("read input file"),
        None => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).expect("read stdin");
            text
        }
    };
    print!("{}", report(&text));
}

#[cfg(test)]
mod tests {
    #[test]
    fn checksum_matches_reference_vector() {
        assert_eq!(super::checksum("a"), 0xaf63dc4c8601ec8c);
    }

    #[test]
    fn report_lists_top_words() {
        let report = super::report("to be or not to be");
        assert!(report.starts_with("words: 6\nunique: 4\n"));
        assert!(report.contains("    2 be\n"));
    }
}
