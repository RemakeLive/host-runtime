#!/usr/bin/env bash
# Default to an isolated native Unix bus; explicit TCP mode for sandboxes denying AF_UNIX.
# Anonymous auth is intentionally allowed ONLY inside this disposable fixture.
# No system/session bus, credentials, application data or external listener.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "${1:-}" != "--tcp" ]]; then
    exec dbus-run-session -- bash -c 'export REMAKELIVE_TEST_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"; cargo test --locked -p remakelive-native --features bus-tests --test tray_bus'
fi
dir=$(mktemp -d)
pid=''
trap '[[ -z "$pid" ]] || kill "$pid" 2>/dev/null || true; rm -rf -- "$dir"' EXIT
cat > "$dir/bus.conf" <<'XML'
<busconfig>
<type>session</type><listen>tcp:host=127.0.0.1,port=0,family=ipv4</listen><auth>ANONYMOUS</auth><allow_anonymous/>
<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy>
</busconfig>
XML
XDG_RUNTIME_DIR="$dir" dbus-daemon --config-file="$dir/bus.conf" --nofork --print-address=1 > "$dir/address" &
pid=$!
for i in {1..50}; do [[ ! -s "$dir/address" ]] || break; sleep 0.1; done
[[ -s "$dir/address" ]] || { echo 'Could not start disposable bus' >&2; exit 1; }
export REMAKELIVE_TEST_BUS_ADDRESS=$(cat "$dir/address")
cargo test --locked -p remakelive-native --features bus-tests --test tray_bus
