#!/usr/bin/env bash
set -euo pipefail

VARIANT="${1:?usage: container.sh <arch-extra|ubuntu-deb|gui>}"
export DEBIAN_FRONTEND=noninteractive

if [ "$VARIANT" = "arch-extra" ]; then
    pacman -Syu --noconfirm --needed \
        globalprotect-openconnect python3 openssl ca-certificates sudo iproute2 procps-ng \
        xdg-utils desktop-file-utils glib2 >/dev/null
    echo "GPCLIENT_PACKAGE=$(pacman -Q globalprotect-openconnect)"
elif [ "$VARIANT" = "ubuntu-deb" ] || [ "$VARIANT" = "gui" ]; then
    apt-get update -qq
    apt-get install -y --no-install-recommends \
        ca-certificates curl dpkg python3 openssl sudo iproute2 procps \
        xdg-utils desktop-file-utils libglib2.0-bin >/dev/null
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
    -days 2 -subj "/CN=Portalis E2E CA" -addext keyUsage=critical,keyCertSign,cRLSign >/dev/null 2>&1
openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr \
    -days 2 -subj "/CN=127.0.0.1" >/dev/null 2>&1
cat > ext.cnf <<'EOF'
subjectAltName=IP:127.0.0.1,DNS:localhost
extendedKeyUsage=serverAuth
basicConstraints=CA:FALSE
keyUsage=digitalSignature,keyEncipherment
EOF
# Python 3.13 and newer verify in strict mode and need this identifier.
{
    cat ext.cnf
    echo "authorityKeyIdentifier=keyid"
} > server-ext.cnf
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
    -out server.crt -days 2 -extfile server-ext.cnf >/dev/null 2>&1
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
if [ "$VARIANT" = "gui" ]; then
    apt-get install -y --no-install-recommends \
        at-spi2-core dbus fonts-dejavu-core gir1.2-atspi-2.0 imagemagick \
        libfontconfig1 libvulkan1 libwayland-client0 libxcb1 libxkbcommon0 \
        libxkbcommon-x11-0 mesa-vulkan-drivers python3-gi xauth xdotool xvfb >/dev/null
    install -m 0755 /e2e-bin/portalis /usr/local/libexec/portalis
else
    install -m 0755 /e2e-bin/gpclient_e2e /usr/local/libexec/portalis-e2e-test
fi

install -m 0755 /src/packaging/tests/e2e/fake_browser.py /usr/local/bin/firefox
update-desktop-database

cp /etc/resolv.conf /opt/portalis-e2e/initial-resolv.conf
LOG_DIR="/logs/$VARIANT"
mkdir -p "$LOG_DIR"
chown -R tester:tester "$LOG_DIR"

reset_state() {
    pkill -f fake_gp_server.py >/dev/null 2>&1 || true
    pkill -x portalis >/dev/null 2>&1 || true
    pkill -x gpauth >/dev/null 2>&1 || true
    rm -f /tmp/portalis-e2e-browser-idle /tmp/portalis-e2e-browser.log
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
    browser_sign_in::scenario_browser_portal
    browser_sign_in::scenario_browser_gateway
    browser_sign_in::scenario_browser_rejected
    browser_sign_in::scenario_browser_cancelled
)
RUNNER=(/usr/local/libexec/portalis-e2e-test --ignored --nocapture --test-threads=1 --exact)
if [ "$VARIANT" = "gui" ]; then
    SCENARIOS=(
        scenario_gui_browser_connect
        scenario_gui_password_connect
        scenario_gui_servers
    )
    RUNNER=(xvfb-run -a -s "-screen 0 1400x1000x24" dbus-run-session --
        python3 -B /src/packaging/tests/e2e/gui/scenarios.py)
fi

failed=0
for scenario in "${SCENARIOS[@]}"; do
    reset_state
    scenario_log="$LOG_DIR/$VARIANT-${scenario##*::}.log"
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
        PORTALIS_E2E_APP=/usr/local/libexec/portalis \
        "${RUNNER[@]}" "$scenario" >"$scenario_log" 2>&1; then
        echo "PASS $scenario"
    else
        echo "FAIL $scenario"
        sed 's/^/  /' "$scenario_log" | tail -n 60 || true
        if [ -s /tmp/portalis-e2e-browser.log ]; then
            echo "  fake browser:"
            tail -n 20 /tmp/portalis-e2e-browser.log | sed 's/^/  /'
        fi
        failed=1
    fi
done

reset_state
exit "$failed"
