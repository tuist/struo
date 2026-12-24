#!/usr/bin/env bash
# Uses this machine itself for the jobs, instead of a virtual machine on it.
# Only for trusted jobs that start virtual machines themselves. Runs as root.
#   direct.sh <Ubuntu release ...>
set -euxo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p /data/jobs
sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
chmod 666 /var/run/docker.sock
for release in "$@"; do
  docker build -q -t "struo-pipelines-ubuntu:$release" --build-arg "RELEASE=$release" - < "$here/Dockerfile"
done
docker run --rm --network host --add-host struo.ghe.com:172.17.0.1 "struo-pipelines-ubuntu:$1" curl -fsS -o /dev/null -w 'hub %{http_code}\n' http://struo.ghe.com:7788/api/v3/rate_limit
# Jobs need name lookups, so show how each image and user fares before they start.
resolvectl status --no-pager | head -20 || true
for release in "$@"; do
  for user in 0 1000; do
    docker run --rm --privileged --network host --user "$user" "struo-pipelines-ubuntu:$release" sh -c '
      echo "LOOKUP $0 user $1: $(grep nameserver /etc/resolv.conf | tr "\n" " ")$(ls -l /etc/resolv.conf)"
      for name in github.com api.github.com raw.githubusercontent.com; do getent ahostsv4 $name | head -1 | grep . || echo "LOOKUP failed: $name"; done' "$release" "$user"
  done
done
echo unix:///var/run/docker.sock > /home/user/pipelines/machine
chown 1000:1000 /home/user/pipelines/machine
free -m; df -h /data
