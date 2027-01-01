# Generate a file for a build

Version numbers, schemas and configuration often end up in generated source files. If the generator is part of the graph, Struo runs it before the code that needs it, and only when its own inputs change. This example generates a C header.

## Connect the generator to the library

You need [Struo](/guide/getting-started#installation) and a C compiler. Run these blocks in the same shell.

```sh
cd "$(mktemp -d)" || exit 1
echo '#define ANSWER @ANSWER@' > config.h.in
cat > answer.c <<'EOF'
#include "config.h"
int answer(void) { return ANSWER; }
EOF
cat > struo.star <<'EOF'
genrule(
    name = "config_header",
    srcs = ["config.h.in"],
    cmd = "sed 's/@ANSWER@/42/' $< > $@",
    outs = ["config.h"],
)

c_library(
    name = "answer",
    srcs = ["answer.c", "./config_header"],
)
EOF
struo build answer
```

You asked for `answer` and Struo built `config_header` first. In the command, `$<` is the source file and `$@` is the file to write. Naming `./config_header` in `srcs` is what connects the two.

## Change one side at a time

```sh
echo '/* no change to the header */' >> answer.c
struo build answer
```

The header is `cached` and the library is `built`. Now change the generator:

```sh
sed 's/42/43/' struo.star > next.star && mv next.star struo.star
struo build answer
```

Both are built, because the library reads the header.

## Read next

- [Graph](/guide/graph): more ways to connect targets.
- [genrule](/reference/prelude/genrule): several outputs, tools and the other variables.
