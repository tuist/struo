extern "C" {
    fn combined() -> i32;
}

fn main() {
    // SAFETY: `combined` takes no arguments and returns a plain integer.
    println!("combined {}", unsafe { combined() });
}
