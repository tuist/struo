#!/usr/bin/env bash
# Prepares a GitHub runner to hold the job machine. Runs as root.
#   host.sh <path to the Node.js binary>
set -euxo pipefail
node=$1
here=$(cd "$(dirname "$0")/.." && pwd)

nproc; free -m; df -h
ls -l /dev/kvm
cat /sys/module/kvm_*/parameters/nested || true
rm -rf /usr/local/lib/android /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL
df -h /

apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends qemu-system-x86 qemu-utils cloud-image-utils jq openssh-client
chmod 666 /dev/kvm

# The prototype assumes this home directory and user id.
getent passwd 1000 || useradd -u 1000 -d /home/user -s /bin/bash user
echo '#1000 ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/pipelines
mkdir -p /home/user/pipelines/node/bin /home/user/pipelines/sessions /home/user/vm /home/user/struo
cp -r "$here" /home/user/prototype
install -m 755 "$node" /home/user/pipelines/node/bin/node

# The machine's traffic leaves through a process of this user, so it must not
# reach the cloud's metadata service or private networks.
for range in 169.254.0.0/16 168.63.129.16/32 10.0.0.0/8 192.168.0.0/16; do
  iptables -I OUTPUT -m owner --uid-owner 1000 -d "$range" -j REJECT
done

cd /home/user/struo
curl -fsSL -o struo.tar.gz https://github.com/tuist/struo/releases/download/4.1.0/struo-4.1.0-x86_64-unknown-linux-gnu.tar.gz
echo '7a371458f33ffe672983e8ba41c6d4b62009880758357ae08fcc62a492fa1e1c  struo.tar.gz' | sha256sum --check
tar -xzf struo.tar.gz
rm struo.tar.gz
find . -type f

chown -R 1000:1000 /home/user
