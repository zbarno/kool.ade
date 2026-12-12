#!/usr/bin/env bash
# Install CI-only Ubuntu prerequisites while ignoring unrelated runner sources.
set -euo pipefail

if (($# == 0)); then
  echo "usage: $0 package [package ...]" >&2
  exit 2
fi

if [[ ! -r /etc/os-release ]]; then
  echo "Ubuntu release metadata is unavailable" >&2
  exit 1
fi
# shellcheck disable=SC1091
. /etc/os-release
codename="${UBUNTU_CODENAME:-${VERSION_CODENAME:-}}"
if [[ "${ID:-}" != ubuntu \
  || ! "${VERSION_ID:-}" =~ ^[0-9]+(\.[0-9]+)?$ \
  || ! "$codename" =~ ^[a-z][a-z0-9]*$ \
  || ! -r /usr/share/keyrings/ubuntu-archive-keyring.gpg ]]; then
  echo "Ubuntu codename or archive signing keyring is unavailable" >&2
  exit 1
fi

architecture="$(dpkg --print-architecture)"
case "$architecture" in
  amd64|i386)
    mirror=https://archive.ubuntu.com/ubuntu
    security_mirror=https://security.ubuntu.com/ubuntu
    ;;
  arm64|armhf|ppc64el|riscv64|s390x)
    mirror=https://ports.ubuntu.com/ubuntu-ports
    security_mirror=$mirror
    ;;
  *) echo "unsupported Ubuntu archive architecture: $architecture" >&2; exit 1 ;;
esac

missing_packages=()
for package in "$@"; do
  if ! dpkg-query -W -f='${db:Status-Status}' "$package" 2>/dev/null | grep -Fxq installed; then
    missing_packages+=("$package")
  fi
done
if ((${#missing_packages[@]} == 0)); then
  exit 0
fi

temp_root="$(realpath -e /tmp)"
temp_root_mode="$(stat -c '%a' "$temp_root")"
if [[ "$temp_root" != /tmp || ! "$temp_root_mode" =~ ^[0-7]*[1357]77$ ]]; then
  echo "APT temporary parent must be the sticky, world-writable /tmp directory" >&2
  exit 1
fi
apt_config="$(mktemp -d "$temp_root/koolade-apt.XXXXXX")"
# shellcheck disable=SC2317,SC2329 # Called by the EXIT trap; both checks may miss trap invocations.
cleanup_apt_config() {
  # apt-get may create root-owned files; remove only the exact private mktemp path.
  if [[ "$apt_config" == "$temp_root"/koolade-apt.* ]]; then
    sudo rm -rf -- "$apt_config"
  else
    echo "refusing to clean unexpected APT state path: $apt_config" >&2
    return 1
  fi
}
trap cleanup_apt_config EXIT
# APT drops archive downloads to _apt. Permit traversal through this private
# child and reading the trusted source definition, while retaining protections
# on APT's lists/cache and partial directories.
chmod 0711 "$apt_config"
mkdir -p "$apt_config/lists/partial" "$apt_config/archives/partial"
cat >"$apt_config/ubuntu.sources" <<EOF
Types: deb
URIs: $mirror
Suites: $codename ${codename}-updates ${codename}-backports
Components: main universe
Architectures: $architecture
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg

Types: deb
URIs: $security_mirror
Suites: ${codename}-security
Components: main universe
Architectures: $architecture
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
EOF
chmod 0644 "$apt_config/ubuntu.sources"

apt_options=(
  -o "Dir::Etc::sourcelist=$apt_config/ubuntu.sources"
  -o Dir::Etc::sourceparts=-
  -o "Dir::State::lists=$apt_config/lists"
  -o "Dir::Cache::archives=$apt_config/archives"
  -o Acquire::http::Timeout=15
  -o Acquire::https::Timeout=15
  -o Acquire::Retries=0
  -o APT::Get::List-Cleanup=0
)
# Each invocation takes at most 5 minutes 20 seconds. The queue-concurrency job
# invokes this twice, leaving over 9 minutes of its 20-minute timeout for setup.
for attempt in 1 2 3; do
  if timeout --signal=TERM --kill-after=5s 45s sudo apt-get "${apt_options[@]}" update \
    && timeout --signal=TERM --kill-after=5s 45s sudo apt-get "${apt_options[@]}" install --yes "${missing_packages[@]}"; then
    exit 0
  fi
  if ((attempt < 3)); then
    echo "::warning::Ubuntu archive package install attempt $attempt failed; retrying in 10s"
    sleep 10
  fi
done
echo "::error::could not install Ubuntu archive packages: $*" >&2
exit 1
