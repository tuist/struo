# Why Struo

Most build and test time goes to work somebody already did. Struo lets your
laptop, your teammates, CI, and coding agents share that work instead of
repeating it, without replacing the tools you use.

## The same work, over and over

You change one line in a README and open a pull request. CI installs the
dependencies, compiles everything, and runs every test, although none of them
read the README. A teammate pulls your branch and their laptop compiles it all
again. Then a coding agent picks up the next task in a fresh copy of the
repository and starts from zero.

The results were identical each time. Nobody could reuse them, because nothing
wrote down what they depended on.

## Write down what the work depends on

Struo keeps that record. For each piece of work it knows the files it reads, the
files it writes, and the settings that affect it. If none of those changed, the
saved result is still right, so Struo restores it. If one changed, only the work
that depends on it runs again.

You get that record in one of three ways:

- Struo reads it from a project it understands, such as a `Cargo.toml` or an
  Xcode project.
- You add comment lines to a script that name its inputs and outputs.
- You describe the work in a `struo.star` file, for the parts nothing else
  covers.

## Why it matters more with coding agents

One developer repeats a slow test a few times a day. Five agents working in five
copies of the repository repeat it all day, at the same time. With shared
results, the first one to finish a test spares the others from running it.

Agents also need to know what they can run. They can ask Struo what the project
contains, build or test exactly one part, and read the outcome as data instead
of guessing from terminal output.

## You keep your tools and choose your infrastructure

Large companies have worked this way for years with build systems such as Bazel,
which usually means describing the whole project in new build files first. With
Struo you can start from one script or an existing project and stop there.

Struo also doesn't tie you to one service. Results can live on your computer, in
a storage bucket you own, on a cache server, or with a hosted
[infrastructure provider](/guide/infrastructure/). You can change that later
without touching your builds.

## When a saved result can be wrong

Struo trusts what you declare. If a script reads a file that you didn't list,
Struo can't see that file change and will restore an old result. Struo can
[run a script with only its declared inputs](/guide/scripted/checks) to catch
this, so check a script before you share its results.

## When you don't need Struo

If your whole build and test run takes a few seconds, there is little to reuse.
If your current build system already shares results reliably, improving it may
cost less than switching.

## Next steps

- [Getting Started](/guide/getting-started): see a result being reused on your
  own computer.
- [Key Concepts](/guide/concepts): the vocabulary, with one example.
- [Bazel Alternatives](/guide/bazel-alternatives): compare Struo with other
  build systems.
