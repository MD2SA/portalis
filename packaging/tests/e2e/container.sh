#!/usr/bin/env bash
set -euo pipefail

VARIANT="${1:?usage: container.sh <arch-extra|ubuntu-deb>}"
export DEBIAN_FRONTEND=noninteractive

if [ "$VARIANT" = "arch-extra" ]; then
    pacman -Syu --noconfirm --needed \
        globalprotect-openconnect python3 openssl ca-certificates sudo iproute2 procps-ng >/dev/null
    echo "GPCLIENT_PACKAGE=$(pacman -Q globalprotect-openconnect)"
elif [ "$VARIANT" = "ubuntu-deb" ]; then
    apt-get update -qq
    apt-get install -y --no-install-recommends \
        ca-certificates curl dpkg python3 openssl sudo iproute2 procps >/dev/null
    if [ -n "${GPCLIENT_DEB_URL:-}" ]; then
        deb_url="$GPCLIENT_DEB_URL"
    else
        deb_url="$(curl -fsSL https://api.github.com/repos/yuezk/GlobalProtect-openconnect/releases/latest | python3 -c '
import json
import sys
release = json.load(sys.stdin)
asset = next(
    item
    for item in release["assets"]
    if item["name"].startswith("globalprotect-openconnect_")
    and item["name"].endswith("_amd64.deb")
)
print(asset["browser_download_url"])
')"
    fi
    echo "GPCLIENT_DEB_URL=$deb_url"
    curl -fL --retry 3 -o /tmp/gpclient.deb "$deb_url"
    apt-get install -y --no-install-recommends /tmp/gpclient.deb >/dev/null
    echo "GPCLIENT_PACKAGE=$(dpkg-query -W -f='${Version}' globalprotect-openconnect)"
else
    echo "unknown variant: $VARIANT" >&2
    exit 2
fi

gpclient_version="$(gpclient --version 2>&1 | head -n 1 || true)"
echo "GPCLIENT_VERSION=$gpclient_version"

if ! id tester >/dev/null 2>&1; then
    useradd -m -s /bin/bash tester
fi
printf '\ntester ALL=(ALL) NOPASSWD: ALL\n' >> /etc/sudoers
chmod 0440 /etc/sudoers

TLS=/opt/portalis-e2e/tls
mkdir -p "$TLS"
cd "$TLS"
openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.crt \
    -days 2 -subj "/CN=Portalis E2E CA" >/dev/null 2>&1
openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr \
    -days 2 -subj "/CN=127.0.0.1" >/dev/null 2>&1
cat > ext.cnf <<'EOF'
subjectAltName=IP:127.0.0.1,DNS:localhost
extendedKeyUsage=serverAuth
basicConstraints=CA:FALSE
keyUsage=digitalSignature,keyEncipherment
EOF
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
    -out server.crt -days 2 -extfile ext.cnf >/dev/null 2>&1
openssl req -newkey rsa:2048 -nodes -keyout untrusted.key -out untrusted.csr \
    -subj "/CN=127.0.0.1" >/dev/null 2>&1
openssl x509 -req -in untrusted.csr -signkey untrusted.key \
    -out untrusted.crt -days 2 -extfile ext.cnf >/dev/null 2>&1
rm -f ca.key server.csr untrusted.csr
chmod 0644 ca.crt server.crt server.key untrusted.crt untrusted.key

if [ -d /etc/ca-certificates/trust-source/anchors ]; then
    cp ca.crt /etc/ca-certificates/trust-source/anchors/portalis-e2e-ca.crt
    trust extract-compat
else
    cp ca.crt /usr/local/share/ca-certificates/portalis-e2e-ca.crt
    update-ca-certificates >/dev/null
fi

install -d -m 0755 /usr/libexec/portalis
install -m 0755 /e2e-bin/portalis-helper /usr/libexec/portalis/portalis-helper
install -d -m 0755 /usr/share/polkit-1/actions
install -m 0644 /src/installers/gui/io.github.md2sa.portalis.policy \
    /usr/share/polkit-1/actions/io.github.md2sa.portalis.policy
install -d -m 0755 /usr/local/libexec
install -m 0755 /e2e-bin/gpclient_e2e /usr/local/libexec/portalis-e2e-test

cp /etc/resolv.conf /opt/portalis-e2e/initial-resolv.conf
LOG_DIR="/logs/$VARIANT"
mkdir -p "$LOG_DIR"
chown -R tester:tester "$LOG_DIR"

reset_state() {
    pkill -f fake_gp_server.py >/dev/null 2>&1 || true
    pkill -x gpclient >/dev/null 2>&1 || true
    sleep 0.2
    pkill -9 -x gpclient >/dev/null 2>&1 || true
    for path in /sys/class/net/tun*; do
        [ -e "$path" ] || continue
        iface="$(basename "$path")"
        ip link set dev "$iface" down >/dev/null 2>&1 || true
        ip link del dev "$iface" >/dev/null 2>&1 || true
    done
    cat /opt/portalis-e2e/initial-resolv.conf > /etc/resolv.conf
    rm -f /var/run/gpclient.lock
    rm -rf /run/portalis-helper /var/run/vpnc
}

SCENARIOS=(
    scenario_connect_disconnect
    scenario_wrong_password
    scenario_server_unreachable
    scenario_host_unresolvable
    scenario_untrusted_certificate
    scenario_server_gone
    scenario_helper_stop_cleanup
)

failed=0
for scenario in "${SCENARIOS[@]}"; do
    reset_state
    scenario_log="$LOG_DIR/$VARIANT-$scenario.log"
    if sudo -u tester env \
        HOME=/home/tester \
        XDG_CACHE_HOME=/home/tester/.cache \
        XDG_CONFIG_HOME=/home/tester/.config \
        PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
        PORTALIS_E2E_CONTAINER=1 \
        PORTALIS_E2E_TLS_DIR="$TLS" \
        PORTALIS_E2E_FAKE_SERVER=/src/packaging/tests/e2e/fake_gp_server.py \
        PORTALIS_E2E_LOG_DIR="$LOG_DIR" \
        PORTALIS_PRIVILEGE=sudo \
        /usr/local/libexec/portalis-e2e-test --ignored --exact "$scenario" \
        --nocapture --test-threads=1 >"$scenario_log" 2>&1; then
        echo "PASS $scenario"
    else
        echo "FAIL $scenario"
        sed 's/^/  /' "$scenario_log" | tail -n 60 || true
        failed=1
    fi
done

reset_state
exit "$failed"
