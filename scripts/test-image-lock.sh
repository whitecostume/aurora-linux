#!/usr/bin/env bash
# The image is immutable. Only the disposable container has these accounts.
set -euo pipefail
image="${AURORA_IMAGE:-ghcr.io/whitecostume/aurora:dev}"
podman run --rm --network none --pull=never -i \
    --entrypoint /usr/bin/bash "$image" -seu <<'CHECK'
set -o pipefail
unset AURORA_LOCK_DEV_PASSWORD AURORA_LOCK_SERVICE
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
first=$(openssl rand -hex 8)
second=$(openssl rand -hex 8)
# Exercise the packaged installer against the disposable container's Fedora
# skeleton. The initial account is an administrator, the other is ordinary.
password_file=$(mktemp)
mkdir -p /var/spool/mail
printf '%s' "$first" >"$password_file"
aurora-install --root / --account auroraqa --password-file "$password_file"
rm -f "$password_file"
useradd -m -s /bin/bash auroraqb
printf 'auroraqb:%s\n' "$second" | chpasswd
for user in auroraqa auroraqb; do
    [[ $(stat -c '%a:%U' "/home/$user") == "700:$user" ]]
    install -d -m 0700 -o "$user" -g "$user" "/run/user/$(id -u "$user")"
done

scene() {
    local user=$1 expected=$2 password=$3 run log
    run="/run/user/$(id -u "$user")"
    log=$(mktemp)
    runuser -u "$user" -- env XDG_RUNTIME_DIR="$run" USER="$user" \
        RUST_LOG=aurora_comp=info dbus-run-session -- \
        aurora-comp --backend headless --no-xwayland --size 800x600 \
        --socket "pam-$RANDOM" --test-lock --test-lock-password "$password" \
        --exit-after-ms 12000 --screenshot-on-unlock --screenshot "$run/unlocked.png" \
        >"$log" 2>&1 || { tail -15 "$log"; exit 1; }
    grep -q 'session lock confirmed' "$log"
    grep -q 'injecting lock password' "$log"
    if [[ $expected == accept ]]; then
        grep -q 'session unlocked' "$log" || { tail -15 "$log"; exit 1; }
        test -s "$run/unlocked.png"
        rm "$run/unlocked.png"
    elif grep -Eq 'session unlocked|lock client disappeared' "$log" || [[ -e "$run/unlocked.png" ]]; then
        echo "Expected $user to remain locked with a live lock client" >&2
        exit 1
    fi
    echo "$user PAM $expected passed"
}

scene auroraqa accept "$first"
scene auroraqb accept "$second"
scene auroraqa reject "$second"
usermod -L auroraqb
scene auroraqb reject "$second"
usermod -U auroraqb
chage -E 2000-01-01 auroraqb
scene auroraqb reject "$second"
CHECK
