#!/usr/bin/env bash
set -euo pipefail

brk=${1:-target/debug/brk}
test_dir=$(mktemp -d)
monitor_pid=

cleanup() {
    local result=$?
    if [[ -n "$monitor_pid" ]]; then
        kill "$monitor_pid" 2>/dev/null || true
        wait "$monitor_pid" 2>/dev/null || true
    fi
    if (( result != 0 )); then
        cat "$test_dir/monitor.log" >&2
    fi
    rm -rf -- "$test_dir"
}
trap cleanup EXIT

export BRK_BACKEND=x11 XDG_RUNTIME_DIR="$test_dir"
port=${BRK_TEST_PORT:-18765}
"$brk" monitor -c /dev/null --condition-only --webhook-port "$port" \
    --webhook 'stretch:Stretch your shoulders' > "$test_dir/monitor.log" 2>&1 &
monitor_pid=$!

await() {
    for ((attempt=0; attempt<100; attempt++)); do
        if "$@"; then
            return 0
        fi
        if ! kill -0 "$monitor_pid" 2>/dev/null; then
            break
        fi
        sleep 0.1
    done
    printf 'Timed out waiting for %s\n' "$*" >&2
    return 1
}

status_matches() {
    "$brk" status 2>/dev/null | awk -v pattern="$1" '$0 ~ pattern { found=1 } END { exit !found }'
}

window_open() {
    xdotool search --onlyvisible --name '^brk$' >/dev/null 2>&1
}

window_closed() {
    ! window_open
}

post_progress() {
    curl --fail --silent --show-error --max-time 3 --data-binary stretch \
        "http://127.0.0.1:$port/?progress=$1"
}

await status_matches '^state: (active|idle)$'
"$brk" break
await status_matches '^break remaining: waiting for condition$'
await window_open
[[ $(post_progress 40) == progress ]]
await status_matches '^webhook progress: 40%$'
[[ $(post_progress 100) == matched ]]
await status_matches '^state: (active|idle)$'
await window_closed

# The next break must be able to grab input again and receive the escape key.
"$brk" break
await status_matches '^state: break$'
await window_open
escape_break() {
    if ! status_matches '^state: (active|idle)$'; then
        xdotool key F9
        return 1
    fi
}
await escape_break
await window_closed

printf 'X11 smoke test passed\n'
