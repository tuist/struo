# Pipelines prototype

Loads a repository's GitHub Actions workflows as a Struo graph and runs them
for one event, on an unmodified Struo 4.1.0. It exists to answer design
questions and is not wired into Struo.

`run.sh` writes a `struo.toml`, which newer versions of Struo ignore. To run on
them, it has to declare the same target in a root `struo.star` instead.

| File | Role |
| --- | --- |
| `expressions.star` | GitHub's expression language |
| `github_actions.star` | Events, jobs, matrices, steps and actions as targets |
| `runner.mjs` | Runs one operation in a job's container. Knows nothing about workflows |
| `hub.mjs` | Read-only GitHub access, and artifact and cache services |
| `Dockerfile` | The job machine |
| `run.sh` | Checks out a public repository, writes the event, runs Struo |
| `ci/` | Prepares a GitHub runner with KVM and runs jobs in a virtual machine on it |

## Run it

It needs Linux, Docker, Node.js 26, `jq`, passwordless `sudo docker`, and a
Struo binary named by `STRUO`.

```sh
docker build -t struo-pipelines-ubuntu:24.04 - < Dockerfile
mkdir -p ~/pipelines/hub ~/pipelines/node/bin
cp "$(node -p process.execPath)" ~/pipelines/node/bin/node
node hub.mjs 172.17.0.1 7788 ~/pipelines/hub &

./run.sh expressjs/express plan vcs.ref_changed         # which workflows start
./run.sh expressjs/express run vcs.ref_changed ci.yml   # run one of them
```

`PIPELINES_PATH` must include `node`. Set `ALL_PATHS=1` to ignore path filters
and `PARTIAL=1` to let a job continue when some matrix rows it needs have no
machine here. `MACHINES` lists the self-hosted runner labels that this Linux
machine stands in for, such as `MACHINES="linux-large linux-small"`. `KEEP`
limits a workflow to the jobs it names, such as `KEEP="lint test"`. Logs are in
`~/pipelines/logs/<run>`.

The runner assumes the home directory `/home/user` and user id 1000.

Jobs that ask for `ubuntu-26.04` need a second image:

```sh
docker build -t struo-pipelines-ubuntu:26.04 --build-arg RELEASE=26.04 - < Dockerfile
```

## Jobs in a virtual machine

Some jobs need what a container cannot safely give them: a Docker daemon,
kernel settings, or a kernel with Landlock. To run jobs in a Linux virtual
machine, write the address of its Docker daemon to `~/pipelines/machine`, such
as `tcp://172.17.0.2:2375`. Remove the file to go back to containers.

The virtual machine needs the images above, a `/data/jobs` directory, and this
machine's `~/pipelines/sessions` mounted at the same path. On a GitHub runner
with KVM, run `ci/host.sh` as root, start the hub, then run `ci/machine.sh` and
`ci/jobs.sh` as user 1000. `ci/direct.sh` replaces the virtual machine with the
runner itself, for trusted jobs that start virtual machines of their own.
`hashFiles` and container actions do not work in this mode yet.

Without hardware virtualization, QEMU can emulate the processor, but jobs run
several times slower and tests with short timeouts can fail. Do not use QEMU
8.2.2 for this: it reads past the end of memory on some AVX instructions,
which crashes the Rust linker now and then. Version 10.2.1 does not. On
10.2.1 Java still crashes now and then: `bazel version` failed in 4 of 12 tries
on 15 emulated processors and in none of 12 on one.

## Isolation

Workflows are untrusted. Without a virtual machine, each job runs in a
container without the Docker socket, credentials or this machine's
environment. With one, the job container is privileged and holds the virtual
machine's Docker socket, so the virtual machine is the only boundary, and jobs
that share it are not isolated from each other. With `ci/direct.sh` there is no
boundary at all.

The host firewall must also block containers from private networks, the metadata
service and local ports other than the hub. `ci/host.sh` blocks private networks
and the metadata service for the virtual machine; nothing here does it for
containers.

The hub refuses every request that would write to GitHub. It is anonymous unless
`HUB_TOKEN` holds a read-only token, which stays in the hub. It issues GitHub
identity tokens only when `HUB_IDENTITY_URL` and `HUB_IDENTITY_TOKEN` are set,
and only for the audiences in `HUB_AUDIENCES`. A job receives the identity token
it asks for, so allow an audience only for code you trust.
