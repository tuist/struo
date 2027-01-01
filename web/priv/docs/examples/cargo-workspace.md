# Build a Cargo workspace

Struo reads `Cargo.toml` itself, so an existing workspace needs no build files of its own. This example has a library and a program that uses it, and shows which of the two gets compiled after an edit.

## Create the workspace

You need [Struo](/guide/getting-started#installation) and a Rust toolchain. Run these blocks in the same shell.

```sh
cd "$(mktemp -d)" || exit 1
mkdir -p cart/src shop/src
cat > Cargo.toml <<'EOF'
[workspace]
members = ["cart", "shop"]
resolver = "2"
EOF
cat > cart/Cargo.toml <<'EOF'
[package]
name = "cart"
version = "0.1.0"
edition = "2021"
EOF
cat > cart/src/lib.rs <<'EOF'
pub fn total(prices: &[u32]) -> u32 {
    prices.iter().sum()
}

#[test]
fn adds_prices() {
    assert_eq!(total(&[2, 3]), 5);
}
EOF
cat > shop/Cargo.toml <<'EOF'
[package]
name = "shop"
version = "0.1.0"
edition = "2021"

[dependencies]
cart = { path = "../cart" }
EOF
cat > shop/src/main.rs <<'EOF'
fn main() {
    println!("total: {}", cart::total(&[2, 3]));
}
EOF
cargo generate-lockfile
```

## Build and run it

```sh
struo build
struo run cargo_shop_bin_shop
struo test
```

The program prints `total: 5`, and the test passes in `cargo_cart_unit_tests`. The other two groups in the test output are empty, because Struo also looks for tests in the program and in the library's documentation. `struo query targets` lists the names Struo gave each crate.

## Edit the program

```sh
sed 's/total:/sum:/' shop/src/main.rs > main.rs && mv main.rs shop/src/main.rs
struo build
```

`cargo_cart` is `cached` and `cargo_shop_bin_shop` is `built`. Nothing in the library changed, so Struo didn't compile it again. Edit `cart/src/lib.rs` instead and both are built, because the program depends on it.

## Read next

- [Rust](/guide/graph/rust): registry crates, features and build scripts.
- [Share results between two checkouts](/examples/shared-cache): reuse a build you did somewhere else.
