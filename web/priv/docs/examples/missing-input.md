# Find a missing input

A script that reads a file it never mentions is the usual reason for a stale result. Struo can't know the file matters, so it hands back the old output after you edit it. This example makes that mistake on purpose, then finds it.

## Get a stale result

With [Struo installed](/guide/getting-started#installation), run these blocks in the same shell. The script joins two files but declares only one.

```sh
cd "$(mktemp -d)" || exit 1
echo Ada > names.txt
echo Hello > greeting.txt
cat > greet.sh <<'EOF'
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo output "message.txt"
cat greeting.txt names.txt > message.txt
EOF
struo exec -- sh greet.sh
echo Hi > greeting.txt
struo exec -- sh greet.sh
cat message.txt
```

The second run is a cache hit and the message still says `Hello`.

## Run it with only its inputs

```sh
struo exec --sandbox inputs -- sh greet.sh
```

Struo copies the declared inputs to an empty directory and runs the script there. It fails, and `cat` names the file it couldn't find: `greeting.txt`.

## Declare the file

```sh
cat > greet.sh <<'EOF'
#!/usr/bin/env -S struo exec -- sh
# struo input "names.txt"
# struo input "greeting.txt"
# struo output "message.txt"
cat greeting.txt names.txt > message.txt
EOF
struo exec --sandbox inputs -- sh greet.sh
struo exec -- sh greet.sh
cat message.txt
```

Now the message starts with `Hi`, and editing either file runs the script again. The check misses files opened by their full path and programs installed on your computer. [Scripts](/guide/scripted#find-an-input-you-forgot) covers what it can and can't see.

## Read next

- [Scripts](/guide/scripted#list-everything-that-changes-the-result): what else a script can declare.
- [Pin a script's tool](/examples/pin-a-tool): stop depending on a program you happen to have.
