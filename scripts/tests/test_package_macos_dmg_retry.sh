#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
tmp_root=$(mktemp -d)
trap 'rm -rf -- "$tmp_root"' EXIT

make_fixture() {
    local name="$1"
    local root="$tmp_root/$name"
    mkdir -p "$root/scripts" "$root/target/release" "$root/assets/brand" "$root/bin" "$root/state"
    cp "$repo_root/scripts/package-macos-dmg.sh" "$root/scripts/"
    : > "$root/target/release/koolade"
    : > "$root/assets/brand/app-icon.png"
    cat > "$root/bin/sips" <<'EOF'
#!/usr/bin/env bash
while (($#)); do
    if [[ "$1" == --out ]]; then : > "$2"; exit 0; fi
    shift
done
exit 1
EOF
    cat > "$root/bin/iconutil" <<'EOF'
#!/usr/bin/env bash
while (($#)); do
    if [[ "$1" == --output ]]; then : > "$2"; exit 0; fi
    shift
done
exit 1
EOF
    cat > "$root/bin/plutil" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
    cat > "$root/bin/mktemp" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[[ "$#" -eq 2 && "$1" == -d && "$2" == *XXXXXX ]] || {
    echo "mktemp requires a directory template ending in XXXXXX" >&2
    exit 64
}
template="$2"
prefix="${template%XXXXXX}"
for suffix in "$$" 1 2 3 4 5; do
    candidate="$prefix$suffix"
    if mkdir "$candidate" 2>/dev/null; then
        chmod 700 "$candidate"
        echo "$candidate"
        exit 0
    fi
done
exit 1
EOF
    cat > "$root/bin/sleep" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$1" >> "$MOCK_STATE/sleeps"
EOF
    cat > "$root/bin/hdiutil" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "$1" == verify ]]; then
    [[ -f "$2" ]] || { echo "verification input is missing" >&2; exit 8; }
    verify_count_file="$MOCK_STATE/verify-count"
    verify_count=0
    [[ ! -f "$verify_count_file" ]] || read -r verify_count < "$verify_count_file"
    verify_count=$((verify_count + 1))
    printf '%s\n' "$verify_count" > "$verify_count_file"
    printf '%s\n' "$2" > "$MOCK_STATE/verified-path"
    echo verified
    case "$MOCK_MODE:$verify_count" in
        verify-transient:1|verify-transient-exhausted:*)
            echo "hdiutil: verify: unable to recognize \"$2\" as a disk image. (Resource temporarily unavailable)" >&2
            echo "hdiutil: verify failed - Resource temporarily unavailable" >&2
            exit 11
            ;;
        verify-transient-wrong-path:*)
            echo 'hdiutil: verify: unable to recognize "/different/package.dmg" as a disk image. (Resource temporarily unavailable)' >&2
            echo "hdiutil: verify failed - Resource temporarily unavailable" >&2
            exit 11
            ;;
        verify-permanent-corruption:*)
            echo "hdiutil: verify: unable to recognize \"$2\" as a disk image. (Input/output error)" >&2
            echo "hdiutil: verify failed - I/O error" >&2
            exit 11
            ;;
        verify-failure:*) echo "verification failed" >&2; exit 6 ;;
        verify-pipeline-error:*) echo "hdiutil: verify failed - I/O error" >&2; exit 13 ;;
    esac
    exit 0
fi
count_file="$MOCK_STATE/count"
count=0
[[ ! -f "$count_file" ]] || read -r count < "$count_file"
count=$((count + 1))
printf '%s\n' "$count" > "$count_file"
output="${@: -1}"
echo "mock create attempt $count"
echo "partial-$count" > "$output"
case "$MOCK_MODE:$count" in
    busy-success:1|busy-exhausted:*) echo "hdiutil: create failed: Resource busy" >&2; exit 1 ;;
    permanent:*) echo "hdiutil: create failed: Invalid argument" >&2; exit 7 ;;
    busy-success:*) exit 0 ;;
    verify-failure:*|verify-transient:*|verify-transient-exhausted:*|verify-transient-wrong-path:*|verify-permanent-corruption:*|verify-pipeline-error:*) exit 0 ;;
    *) exit 9 ;;
esac
EOF
    chmod +x "$root/bin/"*
    printf '%s\n' "$root"
}

run_case() {
    local mode="$1" name="$2" expected_status="$3" expected_calls="$4" expected_verify_calls="${5:-1}"
    if [[ "$mode" == permanent || "$mode" == busy-exhausted ]]; then
        expected_verify_calls=0
    fi
    local root artifact status
    root=$(make_fixture "$name")
    artifact="$root/dist/native/koolade-1.2.3-macos-x86_64.dmg"
    set +e
    PATH="$root/bin:$PATH" MOCK_MODE="$mode" MOCK_STATE="$root/state" \
        bash "$root/scripts/package-macos-dmg.sh" x86_64-apple-darwin 1.2.3 >"$root/output.log" 2>&1
    status=$?
    set -e
    [[ "$status" -eq "$expected_status" ]] || {
        cat "$root/output.log" >&2
        echo "$name: expected status $expected_status, got $status" >&2
        return 1
    }
    local calls=0
    [[ ! -f "$root/state/count" ]] || read -r calls < "$root/state/count"
    [[ "$calls" -eq "$expected_calls" ]] || {
        echo "$name: expected $expected_calls hdiutil creates, got $calls" >&2
        return 1
    }
    local verify_calls=0
    [[ ! -f "$root/state/verify-count" ]] || read -r verify_calls < "$root/state/verify-count"
    [[ "$verify_calls" -eq "$expected_verify_calls" ]] || {
        echo "$name: expected $expected_verify_calls hdiutil verifies, got $verify_calls" >&2
        return 1
    }
    if [[ "$expected_status" -eq 0 ]]; then
        [[ -f "$artifact" ]] || { echo "$name: package was not published" >&2; return 1; }
        [[ "$(cat "$artifact")" == partial-2 || "$mode" != busy-success ]] || {
            echo "$name: published image is not from successful attempt" >&2; return 1;
        }
        [[ -f "$root/dist/native/package-inspection.txt" ]] || {
            echo "$name: verification was not run" >&2; return 1;
        }
    else
        [[ ! -e "$artifact" ]] || { echo "$name: failed image was published" >&2; return 1; }
    fi
    compgen -G "$root/dist/native/.package-create.*" >/dev/null && {
        echo "$name: temporary create files were left behind" >&2; return 1;
    }
    if [[ "$mode" == busy-success ]]; then
        grep -q 'Resource busy' "$root/dist/native/package-creation.log"
        grep -q 'mock create attempt 2' "$root/dist/native/package-creation.log"
        [[ "$(wc -l < "$root/state/sleeps")" -eq 1 ]]
    elif [[ "$mode" == busy-exhausted ]]; then
        grep -q 'mock create attempt 3' "$root/dist/native/package-creation.log"
        [[ "$(wc -l < "$root/state/sleeps")" -eq 2 ]]
    elif [[ "$mode" == permanent || "$mode" == verify-failure ]]; then
        [[ ! -f "$root/state/sleeps" ]]
    fi
}

run_case busy-success recovers 0 2
run_case permanent rejects 7 1
run_case busy-exhausted exhausts 1 3
run_case verify-failure verify-rejects 6 1 1
run_case verify-transient transient-recovers 0 1 2
run_case verify-transient-exhausted transient-exhausts 11 1 3
run_case verify-transient-wrong-path transient-wrong-path-rejects 11 1 1
run_case verify-permanent-corruption permanent-corruption-rejects 11 1 1
run_case verify-pipeline-error verify-pipeline-rejects 13 1 1
root=$(make_fixture preserves-existing)
artifact="$root/dist/native/koolade-1.2.3-macos-x86_64.dmg"
mkdir -p "$(dirname -- "$artifact")"
printf 'existing artifact\n' > "$artifact"
set +e
PATH="$root/bin:$PATH" MOCK_MODE=busy-success MOCK_STATE="$root/state" \
    bash "$root/scripts/package-macos-dmg.sh" x86_64-apple-darwin 1.2.3 >"$root/output.log" 2>&1
status=$?
set -e
[[ "$status" -eq 2 && "$(cat "$artifact")" == 'existing artifact' ]] || {
    echo "existing package was overwritten or not rejected" >&2
    exit 1
}
[[ ! -f "$root/state/count" ]] || { echo "hdiutil ran for existing package" >&2; exit 1; }
echo "macOS DMG retry tests passed"
