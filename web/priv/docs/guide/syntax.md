# Syntax

You write Struo's language in a file called `struo.star`, at the root of your repository. The syntax is [Starlark](https://starlark-lang.org/), a small language that looks like Python. If you can read a Python function call, you can already read most of it.

This page starts with one target and grows it into a small project. To follow along, create a directory called `lists` with two files of words:

```sh
mkdir lists
printf 'pear\napple\npear\n' > lists/allow.txt
printf 'plum\nfig\n' > lists/block.txt
```

## Declare a target

Suppose you want a copy of `allow.txt` that is sorted and has no repeated words. Save this as `struo.star`:

```starlark
genrule(
    name = "allow",
    srcs = ["lists/allow.txt"],
    outs = ["allow.sorted.txt"],
    cmd = "LC_ALL=C sort -u $< > $@",
)
```

Each target is a function call. The function is the kind of target, here `genrule`, which runs a shell command. The arguments are its settings: a name, the files it reads, the files it writes and the command. In the command, `$<` stands for the file it reads and `$@` for the file it writes.

Build it by name and look at the result:

```sh
struo build allow
cat .struo/out/allow/allow.sorted.txt
```

```text
apple
pear
```

Other kinds have other settings. `struo query schema genrule` lists the ones a kind accepts, and the [target kind reference](/reference/prelude) has a page for each.

## Write a function when targets look alike

`block.txt` needs the same treatment. You could copy the target and change three words, but then you have two commands to keep the same. Put the target in a function and call it for each list:

```starlark
def sorted_list(name):
    genrule(
        name = name,
        srcs = [name + ".txt"],
        outs = [name + ".sorted.txt"],
        cmd = "LC_ALL=C sort -u $< > $@",
    )

def lists():
    for name in ["allow", "block"]:
        sorted_list(name)

directory("lists", lists)
```

This replaces everything in `struo.star`. A function that declares targets is called a **macro**. It can take arguments and use `if` and `for` like any other function.

The last line is new too. `directory` runs the function `lists` as if it were inside the `lists` directory, so `allow.txt` means `lists/allow.txt`. The directory also becomes part of each target's name:

```sh
struo query targets
```

```text
targets:
  lists/allow (genrule) [build]
  lists/block (genrule) [build]
```

## Use one target in another

To join the two sorted lists, add a third target at the end of the `lists` function:

```starlark
    genrule(
        name = "all",
        srcs = ["./allow", "./block"],
        outs = ["all.txt"],
        cmd = "cat $(SRCS) > $@",
    )
```

`./allow` is the target called `allow` in the same directory. From anywhere else in the repository you would write `lists/allow`. Because `all` names the other two, one command builds all three in the right order:

```sh
struo build lists/all
cat .struo/out/lists/all/all.txt
```

```text
apple
pear
fig
plum
```

Most kinds name the targets they need in `deps` instead of `srcs`. [Graph](/guide/graph#connect-targets-with-dependencies) explains the difference and how to limit who can depend on a target.

## Split the file

One file is easy to read until several teams edit it. You can move a function into another `.star` file, beside the files it describes, and `load` it.

Put the macro in `rules/lists.star`, where any directory can use it:

```starlark
def sorted_list(name):
    genrule(
        name = name,
        srcs = [name + ".txt"],
        outs = [name + ".sorted.txt"],
        cmd = "LC_ALL=C sort -u $< > $@",
    )
```

Put the function that uses it in `lists/targets.star`. This version asks `glob` for the files instead of naming them, so a new list gets a target as soon as you add the file:

```starlark
load("../rules/lists.star", "sorted_list")

def lists():
    for path in glob(["*.txt"]):
        sorted_list(path.removesuffix(".txt"))
```

The `all` target can stay at the end of this function. It's left out here to keep the example short. Two lines remain in `struo.star`:

```starlark
load("lists/targets.star", "lists")

directory("lists", lists)
```

A path in `load` starts at the root of the repository, or at the current file when it begins with `./` or `../`. Struo reads only `struo.star` and the files it loads, so you can always find a target by starting there.

## Choose a value for each platform

`if` decides while Struo reads the file, before it knows what you are building for. When a setting depends on the platform or on a debug or release build, use `select` and list the value for each case:

```starlark
crate_features = select({
    "release": ["release"],
    "default": [],
})
```

If these lines belong to a target called `app`, `struo build app --config token=release` picks the first one. You can add a `select` to a list or a string with `+`. [Configurations](/guide/graph/configuration) explains where the names come from.

## Write your own target kind

A macro can only combine kinds that exist. If none of them does what you need, write a new one. This kind writes some text to a file, without running a command. Save it as `rules/stamp.star`:

```starlark
def _stamp_impl(ctx):
    out = declare_output(ctx["label"]["name"] + ".txt")
    write_path(out, ctx["attr"]["text"] + "\n")
    return {"label_id": ctx["label"]["id"], "default_output": out, "files": [out]}

stamp = target_kind(
    docs = "Writes `text` to <name>.txt.",
    attrs = [attr("text", "string", required = True, docs = "Text to write.")],
    providers = ["default_output", "files"],
    verbs = [verb("build", ["default"])],
    impl = _stamp_impl,
)
```

The second half describes the kind: its settings, what it gives to other targets and the commands it accepts. The function above it says what to do when somebody builds one. Struo passes it `ctx`, which holds the target's name and settings. `declare_output` names a file it will write, and `write_path` writes it. For a setting that isn't required, use `ctx["attr"].get("suffix", "")`, which returns the second value when nobody set it. Returning `files` is what lets another target name a `stamp` in its `srcs`.

Load it in `struo.star` and call it like any other kind:

```starlark
load("rules/stamp.star", "stamp")

stamp(name = "version", text = "hello 0.1.0")
```

```sh
struo build version
cat .struo/out/version/version.txt
```

```text
hello 0.1.0
```

Struo now treats `stamp` like the kinds it comes with. `struo query schema stamp` prints its settings. If you forget one, `struo query validate-workspace` tells you which:

```text
missing_required_attr: target kind `stamp` requires attribute `text`
  repair: Set `target.attrs.text` to a value of type `string`
```

Keep kinds and macros in separate files, because a file that defines kinds can't share macros. Give every function and variable in those files a name that no other one uses. If two files both define `_impl`, Struo uses the last one it loaded for both. [Modules](/reference/modules) lists everything a kind can do.

## Change the project's settings

Settings for the whole repository are function calls in the same file, outside any `directory`:

```starlark
local_cache(max_size = "50GB")
```

The [manifest reference](/reference/manifest#settings) lists them.

## Let a tool edit the file

You don't have to make every change by hand. [`struo edit apply`](/reference/cli/edit/apply), which agents can also call [over MCP](/reference/mcp/tools#struo_apply_edit), adds, changes and removes targets and leaves your comments and the rest of the file alone. It can't change a target that a macro creates, so edit the macro yourself.

## Read next

Targets say what exists and what depends on what. To say what should happen after a test fails, or to wait for a person, write a [loop](/guide/loops), which is a function in this same file. If your repository has Bazel macros, [most of their calls work here too](/reference/manifest#functions-from-bazel).
