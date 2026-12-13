#!/usr/bin/env bash
# Run real Store and Update1 services with two local UIDs and offline fixtures.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"

if [[ "${1:-}" != --fixture ]]; then
    if (( EUID != 0 )); then
        echo "User app isolation needs root for private mounts and two unprivileged UIDs." >&2
        exit 1
    fi
    cargo build --quiet -p aurora-store -p aurora-updated
    tmp="$(mktemp -d /tmp/aurora-user-apps.XXXXXX)"
    trap 'rm -rf -- "$tmp"' EXIT
    chmod 0755 "$tmp"
    stage_scene_binaries "$tmp/bin" aurora-store aurora-updated
    unshare --mount --propagation private --pid --fork --mount-proc \
        bash "$0" --fixture "$tmp"
    exit
fi

tmp="${2:?missing fixture directory}"
if (( $$ != 1 )); then
    echo "Run the test without --fixture to create its private namespaces." >&2
    exit 1
fi
uid_a=61000
uid_b=61001
for uid in "$uid_a" "$uid_b"; do
    if getent passwd "$uid" >/dev/null; then
        echo "Fixture UID $uid is already in use." >&2
        exit 1
    fi
    install -d -m 0700 -o "$uid" -g "$uid" "$tmp/$uid" "$tmp/$uid/run"
done
{
    cat /etc/passwd
    printf 'aurora-queue-a:x:%s:%s::%s:/bin/bash\n' "$uid_a" "$uid_a" "$tmp/$uid_a"
    printf 'aurora-queue-b:x:%s:%s::%s:/bin/bash\n' "$uid_b" "$uid_b" "$tmp/$uid_b"
} >"$tmp/passwd"
mount --bind "$tmp/passwd" /etc/passwd

cat >"$tmp/system.conf" <<BUS
<busconfig>
  <type>system</type>
  <listen>unix:path=$tmp/system</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="root"/>
    <allow user="aurora-queue-a"/>
    <allow user="aurora-queue-b"/>
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
  </policy>
  <policy user="root"><allow own="org.aurora.Update1"/></policy>
</busconfig>
BUS

cat >"$tmp/bin/bootc" <<'FAKE'
#!/usr/bin/env bash
set -eu
case "$*" in
    'upgrade --check') echo 'Update available: fixture-v2' ;;
    'status --json') printf '{"status":{"booted":{"image":{"version":"fixture-v1"}}}}\n' ;;
    *) exit 2 ;;
esac
FAKE

cat >"$tmp/bin/flatpak" <<'FAKE'
#!/usr/bin/env bash
set -eu
wait_for_release() {
    for _ in {1..250}; do
        [[ ! -e "$HOME/$1" ]] && return
        sleep .04
    done
    echo "fixture release timed out" >&2
    exit 8
}
case "$1 $2" in
    '--user install')
        [[ "$HOME" == "${0%/bin/*}/$EUID" ]]
        echo "Installing ${!#}: 46%"
        wait_for_release hold-store
        ;;
    '--system remote-ls')
        [[ "$EUID" == 0 ]]
        echo 'runtime/org.example.Platform/x86_64/stable'
        ;;
    '--system update')
        [[ "$EUID" == 0 ]]
        echo "$*" >>"${0%/bin/*}/system-calls"
        ;;
    '--user remote-ls' | '--user update')
        [[ "$HOME" == "${0%/bin/*}/$EUID" ]]
        [[ "$XDG_RUNTIME_DIR" == "/run/user/$EUID" ]]
        [[ "$DBUS_SESSION_BUS_ADDRESS" == "unix:path=/run/user/$EUID/bus" ]]
        [[ ! -v FLATPAK_USER_DIR && ! -v XDG_CACHE_HOME && ! -v XDG_CONFIG_HOME ]]
        [[ ! -v XDG_DATA_HOME && ! -v XDG_STATE_HOME ]]
        if [[ "$2" == remote-ls ]]; then
            if [[ -f "$HOME/private-remote" ]]; then
                echo "private remote fixture" >&2
                exit 7
            fi
            printf 'app/org.example.Fixture%d/x86_64/stable\n' 1 2
        else
            echo "$*" >>"$HOME/update-calls"
            echo 'Updating: 73%'
            wait_for_release hold-update
            [[ ! -f "$HOME/fail-update" ]] || exit 7
        fi
        ;;
    *) exit 2 ;;
esac
FAKE
chmod 0755 "$tmp/bin/bootc" "$tmp/bin/flatpak"

python3 - "$tmp" "$uid_a" "$uid_b" <<'PY'
import ast
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import time

root = Path(sys.argv[1])
uids = [int(value) for value in sys.argv[2:]]
alice, bob = uids
homes = {uid: root / str(uid) for uid in uids}
addresses = {uid: f"unix:path={home / 'run/bus'}" for uid, home in homes.items()}
system = f"unix:path={root / 'system'}"
store, update = "org.aurora.Store1", "org.aurora.Update1"
processes = []


def as_user(uid):
    return dict(user=uid, group=uid, extra_groups=[]) if uid else {}


def start(name, command, uid=0, **env):
    with (root / f"{name}.log").open("w") as log:
        processes.append(subprocess.Popen(
            command, env=os.environ | env, stdout=log, stderr=subprocess.STDOUT,
            **as_user(uid),
        ))


def bus_call(uid, address, interface, member, *args):
    path = "/" + interface.replace(".", "/")
    return subprocess.run(
        ["busctl", f"--address={address}", "--json=short", "--timeout=2s",
         "call", interface, path, interface, member, *map(str, args)],
        capture_output=True, text=True, timeout=3, **as_user(uid),
    )


def call(uid, address, interface, member, *args):
    result = bus_call(uid, address, interface, member, *args)
    assert result.returncode == 0, (member, uid, result.stderr)
    return json.loads(result.stdout)["data"] if result.stdout else []


def wait_until(get, ready, description):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        value = get()
        if ready(value):
            return value
        time.sleep(.04)
    raise AssertionError(f"{description}: last observed {value!r}")


def wait_for_service(uid, address, interface, member, *args):
    wait_until(
        lambda: bus_call(uid, address, interface, member, *args),
        lambda result: result.returncode == 0,
        f"{interface} ready for UID {uid}",
    )


def enqueue(uid, app_id):
    request = {"kind": "Install", "app": {"id": app_id, "name": app_id, "remote": "fixture"},
               "name": app_id}
    call(uid, addresses[uid], store, "Enqueue", "s", json.dumps(request))


def snapshot(uid):
    return json.loads(call(uid, addresses[uid], store, "Snapshot", "tt", 0, 0)[0])


def update_call(uid, member, *args):
    return call(uid, system, update, member, *args)


def status(uid, member="GetStatus"):
    return json.loads(update_call(uid, member)[0])


def app_status(uid, serial):
    return update_call(uid, "GetAppUpdate", "t", serial)


def assert_app_hidden(uid, serial):
    result = bus_call(uid, system, update, "GetAppUpdate", "t", serial)
    assert result.returncode != 0 and "no longer available" in result.stderr, result


try:
    for uid, home in homes.items():
        start(f"session-{uid}", ["dbus-daemon", "--session", "--nofork",
                                 f"--address={addresses[uid]}"], uid,
              HOME=str(home), XDG_RUNTIME_DIR=str(home / "run"))
    for uid, home in homes.items():
        wait_until((home / "run/bus").is_socket, bool, f"session bus for UID {uid}")
        start(f"store-{uid}", [root / "bin/aurora-store", "--transactions"], uid,
              HOME=str(home), XDG_STATE_HOME=str(home / "state"),
              XDG_RUNTIME_DIR=str(home / "run"), DBUS_SESSION_BUS_ADDRESS=addresses[uid],
              PATH=f"{root / 'bin'}:{os.environ['PATH']}")
        wait_for_service(uid, addresses[uid], store, "Snapshot", "tt", 0, 0)
        (home / "hold-store").touch()

    a_jobs = [f"org.example.Alpha{i}" for i in range(1, 4)]
    b_job = "org.example.Bravo"
    for app_id in a_jobs:
        enqueue(alice, app_id)
    assert not snapshot(bob)["jobs"]
    enqueue(bob, b_job)
    a_snapshot = wait_until(lambda: snapshot(alice),
                            lambda s: [job["percent"] for job in s["jobs"]] == [46, 46],
                            "Alice's two active jobs at 46%")
    assert [job["id"] for job in a_snapshot["jobs"]] == a_jobs[:2], a_snapshot
    assert [job["app"]["id"] for job in a_snapshot["queued"]] == a_jobs[2:], a_snapshot
    b_snapshot = wait_until(lambda: snapshot(bob),
                            lambda s: [job["percent"] for job in s["jobs"]] == [46],
                            "Bob's one active job at 46%")
    assert [job["id"] for job in b_snapshot["jobs"]] == [b_job], b_snapshot
    assert not b_snapshot["queued"], b_snapshot

    assert bus_call(bob, addresses[alice], store, "Snapshot", "tt", 0, 0).returncode != 0
    assert bus_call(alice, addresses[bob], store, "Snapshot", "tt", 0, 0).returncode != 0
    for app_id in a_jobs:
        call(bob, addresses[bob], store, "Cancel", "s", app_id)
    assert snapshot(alice) == a_snapshot and snapshot(bob) == b_snapshot
    call(alice, addresses[alice], store, "Cancel", "s", a_jobs[-1])
    assert not snapshot(alice)["queued"]
    for uid in uids:
        (homes[uid] / "hold-store").unlink()
    for uid, outcomes in [
        (alice, [{"Cancelled": a_jobs[-1]}, *({"Installed": app_id} for app_id in a_jobs[:2])]),
        (bob, [{"Installed": b_job}]),
    ]:
        result = wait_until(lambda: snapshot(uid), lambda s: not s["jobs"], "queue completion")
        observed = [event for _, event in result["outcomes"]]
        assert len(observed) == len(outcomes) and all(event in observed for event in outcomes), result
        logs = homes[uid] / "state/aurora/store-logs"
        expected = a_jobs[:2] if uid == alice else [b_job]
        assert sorted(p.name for p in logs.iterdir()) == expected
        other = bob if uid == alice else alice
        for job in expected:
            log = logs / job
            info = log.stat()
            assert info.st_uid == uid and stat.S_IMODE(info.st_mode) == 0o600, info
            assert subprocess.run(["test", "-r", log], **as_user(other)).returncode == 1
            transcript = log.read_text()
            assert f"Installing {job}: 46%" in transcript, transcript
            assert all(name not in transcript for name in [*a_jobs, b_job] if name != job), transcript
    print("Store isolation passed: separate active/waiting queues, cancel, outcomes and 0600 logs")

    start("system-bus", ["dbus-daemon", "--nofork", f"--config-file={root / 'system.conf'}"])
    wait_until((root / "system").is_socket, bool, "private system bus")
    start("updated", [root / "bin/aurora-updated"], DBUS_SYSTEM_BUS_ADDRESS=system,
          AURORA_UPDATE_BUS="system", AURORA_UPDATE_ALLOW_DEV="1",
          AURORA_BOOTC=str(root / "bin/bootc"), AURORA_FLATPAK=str(root / "bin/flatpak"),
          AURORA_UPDATE_STATE=str(root / "state/status.json"),
          FLATPAK_USER_DIR=str(root / "wrong-install"),
          **{key: str(root / "wrong-xdg") for key in
             ("XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME")})
    wait_for_service(alice, system, update, "GetStatus")
    wait_for_service(bob, system, update, "GetStatus")
    start("public-signals",
          ["stdbuf", "-oL", "gdbus", "monitor", "--address", system, "--dest", update], bob)
    signals = root / "public-signals.log"
    wait_until(signals.read_text, lambda text: "is owned by" in text, "Bob's signal monitor")

    (homes[alice] / "private-remote").touch()
    result_a = status(alice, "Check")
    unchecked_b = status(bob)
    assert result_a["flatpak_updates"] == 1 and result_a["flatpak_check_failed"], result_a
    assert "private remote fixture" in result_a["flatpak_message"], result_a
    assert unchecked_b["flatpak_updates"] == 1 and not unchecked_b["flatpak_check_failed"], unchecked_b
    result_b = status(bob, "Check")
    assert result_b["flatpak_updates"] == 3 and not result_b["flatpak_check_failed"], result_b
    assert "private remote fixture" in status(alice)["flatpak_message"]

    for uid, other, app_id in [(alice, bob, a_jobs[0]), (bob, alice, b_job)]:
        home = homes[uid]
        (home / "hold-update").touch()
        if uid == alice:
            (home / "fail-update").touch()
        reference = f"app/{app_id}/x86_64/stable"
        serial = update_call(uid, "ApplyApp", "bs", "true", reference)[0]
        wait_until(lambda: app_status(uid, serial), lambda s: s == [True, 73, ""],
                   "owner sees in-flight progress")
        assert_app_hidden(other, serial)
        (home / "hold-update").unlink()
        finished = wait_until(lambda: app_status(uid, serial), lambda s: not s[0],
                              "owner sees finished application update")
        if uid == alice:
            assert "exit status: 7" in finished[2], finished
        else:
            assert finished == [False, 73, ""], finished
        assert_app_hidden(other, serial)
        assert (home / "update-calls").read_text().splitlines() == [
            f"--user update -y --noninteractive --app -- {reference}"
        ]

    update_call(bob, "ApplyApps")
    result_b = wait_until(lambda: status(bob), lambda s: s["phase"] != "applying",
                          "Bob's batch application update")
    assert result_b["message"] == "Applications updated" and result_b["flatpak_updates"] == 0
    assert "private remote fixture" in status(alice)["flatpak_message"]
    assert len((homes[alice] / "update-calls").read_text().splitlines()) == 1
    assert (homes[bob] / "update-calls").read_text().splitlines()[-1] == "--user update -y --noninteractive"
    assert (root / "system-calls").read_text().splitlines() == ["--system update -y --noninteractive"]

    public = wait_until(signals.read_text, lambda text: "Applications updated" in text,
                        "public system operation signal")
    persisted = (root / "state/status.json").read_text()
    for private in ["private remote fixture", "exit status: 7", a_jobs[0], b_job]:
        assert private not in public and private not in persisted, private
    public_states = [
        json.loads(ast.literal_eval(line.split("StateChanged ", 1)[1])[0])
        for line in public.splitlines() if "StateChanged " in line
    ]
    for state in [*public_states, json.loads(persisted)]:
        assert state["flatpak_updates"] == 0 and not state["flatpak_check_failed"], state
        assert state["flatpak_message"] == "", state
    print("Update isolation passed: caller UID and installation, counts, errors, per-app progress, "
          "batch updates, public signals and persisted status")
except Exception:
    for log in sorted(root.glob("*.log")):
        print(f"{log.name}:\n{log.read_text()[-3000:]}", file=sys.stderr)
    raise
finally:
    for process in reversed(processes):
        process.terminate()
    for process in reversed(processes):
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
PY
