# Build a Go module

Point Struo at a directory with a `go.mod` and it finds the packages, programs and tests. This example builds a small module, then edits the program without touching the package it imports.

## Create the module

You need [Struo](/guide/getting-started#installation) and Go 1.24 or later. Run these blocks in the same shell.

```sh
cd "$(mktemp -d)" || exit 1
mkdir -p cart cmd/shop
cat > go.mod <<'EOF'
module example.com/shop

go 1.24
EOF
cat > cart/cart.go <<'EOF'
package cart

func Total(a, b int) int { return a + b }
EOF
cat > cart/cart_test.go <<'EOF'
package cart

import "testing"

func TestTotal(t *testing.T) {
	if Total(2, 3) != 5 {
		t.Fatal("wrong total")
	}
}
EOF
cat > cmd/shop/main.go <<'EOF'
package main

import (
	"fmt"

	"example.com/shop/cart"
)

func main() { fmt.Println("total:", cart.Total(2, 3)) }
EOF
```

## Build, run and test

```sh
struo build
struo run go_cmd_shop
struo test
```

The program prints `total: 5` and `go_cart_test` passes. The long `go-package-…` names in the build output are steps Struo uses to read the module.

## Edit the program

```sh
sed 's/total:/sum:/' cmd/shop/main.go > main.go && mv main.go cmd/shop/main.go
struo build
```

`go_cart` is `cached` and `go_cmd_shop` is `built`. Struo also rereads the list of packages, which is quick, and compiles only the program.

## Read next

- [Go](/guide/graph/go): modules with dependencies, workspaces and test options.
- [Preview affected tests](/examples/affected-tests): see which tests an edit reaches.
