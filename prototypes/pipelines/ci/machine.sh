#!/usr/bin/env bash
# Starts the virtual machine that jobs run in, and writes its Docker address.
set -euxo pipefail
cd ~/vm
name=ubuntu-24.04-minimal-cloudimg-amd64.img
base=https://cloud-images.ubuntu.com/minimal/releases/noble/release
curl -fsSLO "$base/$name"
curl -fsSL "$base/SHA256SUMS" | grep -F "*$name" | sha256sum --check
qemu-img convert -O qcow2 "$name" root.qcow2
rm "$name"
qemu-img resize -q root.qcow2 12G
qemu-img create -q -f qcow2 data.qcow2 100G

ssh-keygen -q -t ed25519 -N '' -f key
# This image creates files that others can read, which ssh refuses.
chmod 600 key
cat > user-data <<EOF
#cloud-config
users: [{name: root, ssh_authorized_keys: ["$(cat key.pub)"]}]
disable_root: false
EOF
echo 'instance-id: job' > meta-data
cloud-localds seed.img user-data meta-data

memory=$(( $(awk '/MemTotal/ {print $2}' /proc/meminfo) / 1024 - 2560 ))
qemu-system-x86_64 -machine q35 -accel kvm -cpu host -smp "${CPUS:-$(nproc)}" -m "${memory}M" -display none -serial file:console.log \
  -drive file=root.qcow2,if=virtio,discard=unmap,cache=unsafe -drive file=data.qcow2,if=virtio,discard=unmap,cache=unsafe \
  -drive file=seed.img,if=virtio,format=raw \
  -virtfs local,path="$HOME/pipelines/sessions",mount_tag=sessions,security_model=none,multidevs=remap \
  -device virtio-net-pci,netdev=n -netdev user,id=n,hostfwd=tcp:127.0.0.1:2222-:22,hostfwd=tcp:127.0.0.1:2375-:2375 \
  -daemonize

guest() { ssh -o LogLevel=ERROR -i key -p 2222 -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 root@127.0.0.1 "$@"; }
for attempt in $(seq 60); do
  guest true < /dev/null && break
  [ "$attempt" = 60 ] && { tail -n 40 console.log; exit 1; }
  sleep 3
done
guest 'cloud-init status --wait' || true
guest 'mkdir -p /home/user/pipelines/node/bin /home/user/pipelines/sessions'
guest 'cat > /home/user/pipelines/node/bin/node && chmod +x /home/user/pipelines/node/bin/node' < ~/pipelines/node/bin/node
guest 'cat > /root/job.Dockerfile' < ~/prototype/Dockerfile
guest 'cat > /root/guest.sh' < ~/prototype/ci/guest.sh
guest "bash /root/guest.sh $IMAGES < /dev/null"
echo tcp://127.0.0.1:2375 > ~/pipelines/machine
df -h /
