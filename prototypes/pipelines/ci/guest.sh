# Runs inside the virtual machine, as root: guest.sh <Ubuntu release ...>
set -euxo pipefail
export DEBIAN_FRONTEND=noninteractive
uname -r; cat /sys/kernel/security/lsm; echo; ls -l /dev/kvm || true
mkfs.ext4 -q -m 0 /dev/vdb
mkdir -p /data
mount -o discard /dev/vdb /data
mkdir -p /data/jobs /data/docker /data/containerd /etc/docker /etc/systemd/system/docker.service.d
apt-get update -qq
modprobe 9p || apt-get install -y -qq --no-install-recommends "linux-modules-extra-$(uname -r)"
mount -t 9p -o trans=virtio,version=9p2000.L,msize=512000 sessions /home/user/pipelines/sessions

# Memory is tighter here than on the runners these jobs were written for.
fallocate -l 8G /data/swap; chmod 600 /data/swap; mkswap /data/swap; swapon /data/swap

# Ubuntu stops unprivileged sandboxes from setting up their network. Tuist's
# runners do not, and jobs written for them rely on it.
probe() { runuser -u nobody -- unshare --user --map-root-user --net ip link set lo up && echo "$1: sandbox network works" || echo "$1: sandbox network refused"; }
probe before
sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
probe after

# The names service lets containers and image builds find the hub.
echo '{"data-root":"/data/docker","bip":"172.31.0.1/24","dns":["172.31.0.1"],"hosts":["unix:///var/run/docker.sock","tcp://0.0.0.0:2375"]}' > /etc/docker/daemon.json
printf '[Service]\nExecStart=\nExecStart=/usr/bin/dockerd --containerd=/run/containerd/containerd.sock\n' > /etc/systemd/system/docker.service.d/hosts.conf
ln -sfn /data/containerd /var/lib/containerd
apt-get install -y -qq --no-install-recommends docker.io apparmor dnsmasq-base
cat > /etc/systemd/system/names.service <<'U'
[Unit]
After=docker.service
[Service]
ExecStart=/usr/sbin/dnsmasq -k --no-resolv --no-hosts --server=10.0.2.3 --address=/struo.ghe.com/172.17.0.1 --listen-address=172.31.0.1 --bind-dynamic
Restart=always
RestartSec=2
[Install]
WantedBy=multi-user.target
U
systemctl daemon-reload
systemctl restart docker
systemctl enable --now names
sleep 3

for release in "$@"; do
  docker build -t "struo-pipelines-ubuntu:$release" --build-arg "RELEASE=$release" - < /root/job.Dockerfile
done
docker builder prune -af > /dev/null
docker run --rm "struo-pipelines-ubuntu:$1" sh -c 'getent hosts struo.ghe.com && curl -fsS -o /dev/null -w "hub %{http_code}\n" http://struo.ghe.com:7788/api/v3/rate_limit'
# These must stay out of reach.
for address in 169.254.169.254/80 168.63.129.16/80; do
  if timeout 4 bash -c "</dev/tcp/$address" 2> /dev/null; then echo "reachable: $address"; exit 1; fi
done
free -m; df -h /data
echo MACHINE-READY
