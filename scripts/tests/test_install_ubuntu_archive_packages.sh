#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
grep -F "scripts/install-ubuntu-archive-packages.sh" "$repo_root/.github/workflows/ci.yml" >/dev/null
grep -F "scripts/install-ubuntu-archive-packages.sh \\" "$repo_root/.github/workflows/native-desktop.yml" >/dev/null
grep -F "\${GITHUB_ACTIONS:-}\" = true" "$repo_root/tests/fixtures/runtime_qa/desktop/build.sh" >/dev/null
grep -F 'scripts/install-ubuntu-archive-packages.sh" libx11-dev' \
  "$repo_root/tests/fixtures/runtime_qa/desktop/build.sh" >/dev/null
grep -F "\$helper apt-get update -qq" "$repo_root/tests/fixtures/runtime_qa/desktop/build.sh" >/dev/null
fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT
mkdir -p "$fixture/bin" "$fixture/temp"
chmod 1777 "$fixture/temp"
printf '%s\n' 'ID=ubuntu' 'VERSION_ID="24.04"' 'VERSION_CODENAME=noble' >"$fixture/os-release"
: >"$fixture/keyring.gpg"

# Redirect host metadata paths in a disposable script copy. All package and
# privilege commands are mocked; no network, sudo, or host APT state is used.
sed \
  -e "s|/etc/os-release|$fixture/os-release|" \
  -e "s|/usr/share/keyrings/ubuntu-archive-keyring.gpg|$fixture/keyring.gpg|" \
  -e "s|realpath -e /tmp|realpath -e $fixture/temp|" \
  -e "s|\[\[ \"\$temp_root\" != /tmp|[[ \"\$temp_root\" != $fixture/temp|" \
  "$repo_root/scripts/install-ubuntu-archive-packages.sh" >"$fixture/installer.sh"
chmod +x "$fixture/installer.sh"

cat >"$fixture/bin/dpkg" <<'EOF'
#!/usr/bin/env bash
[[ "${1:-}" == --print-architecture ]] || exit 2
printf '%s\n' "${FIXTURE_ARCH:-amd64}"
EOF
cat >"$fixture/bin/dpkg-query" <<'EOF'
#!/usr/bin/env bash
[[ "${1:-}" == -W && "${2:-}" == "-f=\${db:Status-Status}" && $# == 3 ]] || exit 2
if [[ " ${FIXTURE_INSTALLED:-} " == *" ${3} "* ]]; then
  printf 'installed\n'
  exit 0
fi
printf 'not-installed\n'
exit 1
EOF
cat >"$fixture/bin/sudo" <<'EOF'
#!/usr/bin/env bash
printf 'sudo' >>"$FIXTURE_LOG"
printf ' <%s>' "$@" >>"$FIXTURE_LOG"
printf '\n' >>"$FIXTURE_LOG"
"$@"
EOF
cat >"$fixture/bin/apt-get" <<'EOF'
#!/usr/bin/env bash
printf 'apt-get' >>"$FIXTURE_LOG"
printf ' <%s>' "$@" >>"$FIXTURE_LOG"
printf '\n' >>"$FIXTURE_LOG"
for arg in "$@"; do
  case "$arg" in
    Dir::Etc::sourcelist=*) source_file="${arg#*=}" ;;
  esac
done
grep -F 'Signed-By: '"$FIXTURE_KEYRING" "$source_file" >/dev/null
apt_config="$(dirname "$source_file")"
[[ "$(stat -c '%a' "$apt_config")" == 711 ]]
[[ "$(stat -c '%a' "$source_file")" == 644 ]]
[[ -x "$apt_config" && -r "$source_file" ]]
[[ "$(stat -c '%a' "$(dirname "$apt_config")")" == 1777 ]]
case "${FIXTURE_ARCH:-amd64}" in
  amd64|i386)
    expected_uri=https://archive.ubuntu.com/ubuntu
    expected_security_uri=https://security.ubuntu.com/ubuntu
    ;;
  arm64|armhf|ppc64el|riscv64|s390x)
    expected_uri=https://ports.ubuntu.com/ubuntu-ports
    expected_security_uri=$expected_uri
    ;;
  *) echo "unexpected architecture in fixture: ${FIXTURE_ARCH:-amd64}" >&2; exit 1 ;;
esac
grep -F "URIs: $expected_uri" "$source_file" >/dev/null
grep -F "URIs: $expected_security_uri" "$source_file" >/dev/null
grep -F "Suites: noble noble-updates noble-backports" "$source_file" >/dev/null
grep -F "Suites: noble-security" "$source_file" >/dev/null
printf 'source %s\n' "$expected_uri" >>"$FIXTURE_LOG"
printf 'security-source %s\n' "$expected_security_uri" >>"$FIXTURE_LOG"
mkdir -p "$(dirname "$source_file")/lists/partial" "$(dirname "$source_file")/archives/partial"
if [[ "${FAIL_APT:-0}" == 1 ]]; then exit 1; fi
EOF
cat >"$fixture/bin/sleep" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
cat >"$fixture/bin/timeout" <<'EOF'
#!/usr/bin/env bash
printf 'timeout' >>"$FIXTURE_LOG"
while [[ "${1:-}" == --* ]]; do
  printf ' <%s>' "$1" >>"$FIXTURE_LOG"
  shift
done
printf ' <%s>\n' "$1" >>"$FIXTURE_LOG"
shift
"$@"
EOF
chmod +x "$fixture/bin/"*

assert_temp_empty() {
  if find "$RUNNER_TEMP" -mindepth 1 -print -quit | grep -q .; then
    echo "installer left APT state in RUNNER_TEMP" >&2
    return 1
  fi
}

export PATH="$fixture/bin:$PATH"
export RUNNER_TEMP="$fixture/temp"
export FIXTURE_KEYRING="$fixture/keyring.gpg"
export FIXTURE_LOG="$fixture/commands.log"

"$fixture/installer.sh" uidmap
grep -F 'source https://archive.ubuntu.com/ubuntu' "$FIXTURE_LOG" >/dev/null
grep -F 'security-source https://security.ubuntu.com/ubuntu' "$FIXTURE_LOG" >/dev/null
grep -F 'Acquire::http::Timeout=15' "$FIXTURE_LOG" >/dev/null
grep -F 'Acquire::https::Timeout=15' "$FIXTURE_LOG" >/dev/null
grep -F 'Acquire::Retries=0' "$FIXTURE_LOG" >/dev/null
grep -F 'timeout <--signal=TERM> <--kill-after=5s> <45s>' "$FIXTURE_LOG" >/dev/null
grep -F "sudo <rm> <-rf> <--> <$RUNNER_TEMP/koolade-apt." "$FIXTURE_LOG" >/dev/null
assert_temp_empty

# Mixed state keeps the installed runner package out of apt-get install.
: >"$FIXTURE_LOG"
FIXTURE_INSTALLED=slirp4netns "$fixture/installer.sh" uidmap slirp4netns
install_line="$(grep '^apt-get .*<install> <--yes>' "$FIXTURE_LOG")"
if [[ "$install_line" != *'<install> <--yes> <uidmap>' ]]; then
  echo "installer attempted to reinstall an installed package" >&2
  exit 1
fi
assert_temp_empty

# An all-installed request exits without invoking APT.
: >"$FIXTURE_LOG"
FIXTURE_INSTALLED='uidmap slirp4netns' "$fixture/installer.sh" uidmap slirp4netns
[[ ! -s "$FIXTURE_LOG" ]]
assert_temp_empty

: >"$FIXTURE_LOG"
FIXTURE_ARCH=i386 "$fixture/installer.sh" uidmap
grep -F 'source https://archive.ubuntu.com/ubuntu' "$FIXTURE_LOG" >/dev/null
grep -F 'security-source https://security.ubuntu.com/ubuntu' "$FIXTURE_LOG" >/dev/null
assert_temp_empty

: >"$FIXTURE_LOG"
FIXTURE_ARCH=arm64 "$fixture/installer.sh" uidmap
grep -F 'source https://ports.ubuntu.com/ubuntu-ports' "$FIXTURE_LOG" >/dev/null
grep -F 'security-source https://ports.ubuntu.com/ubuntu-ports' "$FIXTURE_LOG" >/dev/null
assert_temp_empty

: >"$FIXTURE_LOG"
if FIXTURE_ARCH=loongarch64 "$fixture/installer.sh" uidmap >/dev/null 2>&1; then
  echo "installer accepted an unsupported architecture" >&2
  exit 1
fi
[[ ! -s "$FIXTURE_LOG" ]]

: >"$FIXTURE_LOG"
sed -i 's/ID=ubuntu/ID=debian/' "$fixture/os-release"
if "$fixture/installer.sh" uidmap >/dev/null 2>&1; then
  echo "installer accepted a non-Ubuntu distribution" >&2
  exit 1
fi
[[ ! -s "$FIXTURE_LOG" ]]
sed -i 's/ID=debian/ID=ubuntu/' "$fixture/os-release"

: >"$FIXTURE_LOG"
if FAIL_APT=1 "$fixture/installer.sh" uidmap >/dev/null 2>&1; then
  echo "installer unexpectedly succeeded after repeated APT failures" >&2
  exit 1
fi
[[ "$(grep -c '^sudo <apt-get>' "$FIXTURE_LOG")" -eq 3 ]]
assert_temp_empty
echo "Ubuntu APT installer fixture passed"
