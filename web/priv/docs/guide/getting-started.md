# Getting started

Struo runs the work around your code, such as building it, testing it and running scripts, and skips the parts that don't have to run again. The quickest way to understand it is to watch that happen. You'll install Struo and describe one small script, in a folder you can delete afterwards. You don't need an account.

## Installation

Struo is a command-line program. These commands download the latest release into `~/.local/bin`:

::: code-group
```sh [macOS]
version=$(basename "$(curl -fsSLo /dev/null -w '%{url_effective}' https://github.com/tuist/struo/releases/latest)")
mkdir -p ~/.local/bin
curl -fsSL "https://github.com/tuist/struo/releases/download/$version/struo-$version-$(uname -m | sed s/arm64/aarch64/)-apple-darwin.tar.gz" | tar -xz -C ~/.local/bin
```

```sh [Linux]
version=$(basename "$(curl -fsSLo /dev/null -w '%{url_effective}' https://github.com/tuist/struo/releases/latest)")
mkdir -p ~/.local/bin
curl -fsSL "https://github.com/tuist/struo/releases/download/$version/struo-$version-$(uname -m)-unknown-linux-gnu.tar.gz" | tar -xz -C ~/.local/bin
```
:::

Check that your terminal can find it:

```sh
struo --version
```

If it can't, add `~/.local/bin` to your `PATH`. On a small Linux image that reports a missing `libasound.so.2`, install the `libasound2` package, which Struo needs to start. The [release page](https://github.com/tuist/struo/releases/latest) has the Windows download and a checksum for every file.

## Give it some work

You need a job worth repeating. Counting the words in *Frankenstein* will do, since anyone can download the book:

```sh
mkdir frankenstein && cd frankenstein
curl -fsSLo book.txt https://www.gutenberg.org/cache/epub/84/pg84.txt
```

Save this next to it as `words.sh`:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo input "book.txt"
# struo output "words.txt"

echo "Counting words..."
tr -cs 'A-Za-z' '\n' < book.txt |
  tr 'A-Z' 'a-z' |
  sort | uniq -c | sort -rn > words.txt
```

It's an ordinary shell script, apart from the first three lines. They hand the script to Struo and say which file it reads and which one it writes. Now run it:

```sh
chmod +x words.sh
./words.sh
```

```text
Counting words...
struo: cache miss action=3dddd6db… exit=0
```

A **cache miss** means Struo had no saved result for this script and this book, so it did the counting. Open `words.txt` and you'll find that "the" wins.

## Run it again

Delete the result first, so there's no doubt about where the next one comes from:

```sh
rm words.txt
./words.sh
```

```text
Counting words...
struo: cache hit action=3dddd6db… exit=0
```

`words.txt` is back, and nothing was counted. Struo saved the file the first time and has now put it back. Even `Counting words...` is a replay, because Struo keeps what a script prints too.

## Change the book

Add a line to the end, keeping a copy of the original:

```sh
cp book.txt original.txt
echo "The end." >> book.txt
./words.sh
```

That's a miss, as it should be: the book is different, so the old count is wrong. Now put the original back:

```sh
mv original.txt book.txt
./words.sh
```

This one is a hit. Struo compares what's in the files, not when you saved them, and it still has the count for the original book. The same thing happens when you switch back to a branch you've already built.

It can only compare the files you tell it about. If `words.sh` also read a list of words to ignore, and you forgot to name that file, editing the list would give you the old count. [Scripts](/guide/scripted#find-an-input-you-forgot) shows how to catch that.

## Try your own project

You won't have to describe every step like this. If your project has a `Cargo.toml`, a `Package.swift` or another [file Struo can read](/guide/graph/ecosystems), it works out the steps itself:

```sh
cd path/to/your/project
struo build
struo build
```

The second build should have little left to do. Change one file and build again to see which parts Struo repeats.

If Struo finds nothing it can read, describe the steps in a file named `struo.star`. [Syntax](/guide/syntax) shows how.

## Read next

[Key concepts](/guide/concepts) puts names to what you just saw. If you'd rather start from a script you already have, go to [Scripts](/guide/scripted). And if a coding agent does your typing, [connect it to Struo](/guide/harness).
