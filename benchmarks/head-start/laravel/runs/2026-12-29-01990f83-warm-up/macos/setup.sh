set -e
cd ~/bench; sw_vers -productVersion; sysctl -n hw.ncpu hw.memsize; which mise rustup || true
[ -d struo ] || git clone -q https://github.com/tuist/struo.git struo
cd struo; git fetch -q ../warm.bundle HEAD:refs/heads/warm; git checkout -q --detach d532f1651c5634bd56b7c22fa7f353f7039ddc6c; git log --oneline -1
export MISE_YES=1
time mise exec rust@1.100.1 -- cargo build --locked --release -p struo-cli --bin struo
cp target/release/struo ../struo-new
git checkout -q --detach 01990f8332e8ece2dbae20903f26f1eb3a2effe6
time mise exec rust@1.100.1 -- cargo build --locked --release -p struo-cli --bin struo
cp target/release/struo ../struo-base; git checkout -q --detach d532f1651c5634bd56b7c22fa7f353f7039ddc6c
[ -d ../source ] || git clone -q https://github.com/laravel/rust-framework.git ../source; git -C ../source checkout -q --detach ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
ls -la ..; df -h ~ | tail -1; echo SETUP DONE
