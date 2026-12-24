# The job machine. GitHub's own images preinstall far more; each tool missing
# here is a step that fails, or worse, passes with an empty result.
ARG RELEASE=24.04
FROM catthehacker/ubuntu:act-${RELEASE}
RUN npm install --global yarn@1.22.22 && ln -s "$(npm prefix --global)/bin/yarn" /usr/local/bin/yarn
# Hosted machines have package lists, so workflows install without updating.
RUN apt-get update && apt-get install --yes --no-install-recommends xvfb
RUN apt-get install --yes --no-install-recommends gh
# GitHub's runners have GNU awk, as this base image does. Struo's tests are
# written for a runner where awk prints no warning about their scripts.
RUN apt-get install --yes --no-install-recommends mawk && update-alternatives --set awk /usr/bin/mawk
RUN curl --fail --silent --show-error https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init --output /usr/local/bin/rustup \
  && chmod +x /usr/local/bin/rustup \
  && for tool in cargo cargo-clippy cargo-fmt clippy-driver rustc rustdoc rustfmt; do ln -s rustup "/usr/local/bin/$tool"; done
# `cargo install` writes here, and GitHub's image has it on the path.
ENV PATH=/home/runner/.cargo/bin:$PATH
ENV LANG=C.UTF-8
