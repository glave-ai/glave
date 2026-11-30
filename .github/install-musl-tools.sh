#!/bin/sh
# Installs musl-tools, musl's compiler wrapper for the C in glave's dependencies, for every job
# that builds glave for musl. GitHub's ubuntu-26.04 image as provisioned on AWS has had no Ubuntu
# source at all, only packages.microsoft.com, so apt found no musl-tools (#1713). There this says
# so, shows the sources the runner has, and adds Ubuntu's archive for the image's own release,
# as a deb822 file, the format Ubuntu's images list theirs in since 24.04 and apt reads on 22.04
# too, checked against the archive's keyring the image ships.
set -eu
sudo apt-get update -q
if ! apt-cache show musl-tools >/dev/null 2>&1; then
  echo "::warning::apt finds no musl-tools: this runner has no Ubuntu source, so Ubuntu's archive is added (#1713)"
  for sources in /etc/apt/sources.list /etc/apt/sources.list.d/* /etc/apt/apt-mirrors.txt; do
    if [ -f "$sources" ]; then
      echo "--- $sources"
      cat "$sources"
    else
      echo "--- $sources: none"
    fi
  done
  # shellcheck source=/dev/null
  codename="$(. /etc/os-release && echo "$VERSION_CODENAME")"
  echo "--- adding /etc/apt/sources.list.d/ubuntu-archive.sources"
  sudo tee /etc/apt/sources.list.d/ubuntu-archive.sources <<EOF
Types: deb
URIs: http://archive.ubuntu.com/ubuntu
Suites: $codename
Components: main universe
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
EOF
  sudo apt-get update -q
fi
sudo apt-get install -y -q musl-tools
