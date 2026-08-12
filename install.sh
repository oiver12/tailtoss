#!/usr/bin/env bash
# tailtoss installer — entirely user-local, no sudo, no apt.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

BIN_DIR="$HOME/.local/bin"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
APP_DIR="$HOME/.local/share/applications"
METAINFO_DIR="$HOME/.local/share/metainfo"
SERVICE_DIR="$HOME/.config/systemd/user"
DBUS_DIR="$HOME/.local/share/dbus-1/services"
AUTOSTART_DIR="$HOME/.config/autostart"
CONFIG_DIR="$HOME/.config/tailtoss"

APP_ID="com.github.oliver.tailtoss"

PROFILE="release"
DO_BUILD=1
DO_RECV=1
DO_DAEMON=1
DAEMON_MODE="autostart"   # autostart | service | none

c_reset=$'\033[0m'; c_bold=$'\033[1m'; c_green=$'\033[32m'; c_yellow=$'\033[33m'; c_red=$'\033[31m'
section() { printf '\n%s==>%s %s%s\n' "$c_bold" "$c_reset" "$1" "$c_reset"; }
ok()      { printf '  %s✓%s %s\n' "$c_green" "$c_reset" "$1"; }
warn()    { printf '  %s!%s %s\n' "$c_yellow" "$c_reset" "$1"; }
err()     { printf '  %s✗%s %s\n' "$c_red" "$c_reset" "$1" >&2; }

usage() {
    cat <<USAGE
Usage: ./install.sh [options]

  --debug         install the debug build instead of release
  --no-build      skip cargo build, install whatever is already in target/
  --service       run the tray/daemon from a systemd user unit instead of autostart
  --no-daemon     do not enable the tray/clipboard daemon at all
  --no-recv       do not enable the Taildrop receiver service
  --shortcuts     print the COSMIC shortcut snippet and exit
  -h, --help      this message
USAGE
}

while [ $# -gt 0 ]; do
    case "$1" in
        --debug)     PROFILE="debug" ;;
        --no-build)  DO_BUILD=0 ;;
        --service)   DAEMON_MODE="service" ;;
        --no-daemon) DAEMON_MODE="none"; DO_DAEMON=0 ;;
        --no-recv)   DO_RECV=0 ;;
        --shortcuts) cat "$REPO_DIR/resources/shortcuts.ron.snippet"; exit 0 ;;
        -h|--help)   usage; exit 0 ;;
        *) err "unknown option: $1"; usage; exit 2 ;;
    esac
    shift
done

section "Checking prerequisites"
if ! command -v cargo >/dev/null 2>&1 && [ "$DO_BUILD" = "1" ]; then
    err "cargo not found. Install Rust from https://rustup.rs, or pass --no-build."
    exit 1
fi
ok "cargo $( (cargo --version 2>/dev/null || echo '-') | awk '{print $2}')"

if command -v tailscale >/dev/null 2>&1; then
    ok "tailscale $(tailscale version 2>/dev/null | head -1)"
    state="$(tailscale status --json 2>/dev/null | sed -n 's/.*"BackendState": *"\([^"]*\)".*/\1/p' | head -1)"
    case "$state" in
        Running) ok "tailscale is logged in" ;;
        "")      warn "could not read tailscale state; is tailscaled running?" ;;
        *)       warn "tailscale BackendState=$state — run 'tailscale up' before sending" ;;
    esac
else
    warn "tailscale not found in PATH — tailtoss will install, but cannot send until it is"
fi

for b in wl-paste wl-copy; do
    command -v "$b" >/dev/null 2>&1 && ok "$b" || warn "$b missing — install wl-clipboard for the fastest clipboard path"
done

section "Building ($PROFILE)"
if [ "$DO_BUILD" = "1" ]; then
    if [ "$PROFILE" = "release" ]; then
        ( cd "$REPO_DIR" && cargo build --release --workspace )
    else
        ( cd "$REPO_DIR" && cargo build --workspace )
    fi
    ok "built"
else
    warn "skipped (--no-build)"
fi

TARGET="$REPO_DIR/target/$PROFILE"
for b in tailtoss tailtoss-ui; do
    [ -x "$TARGET/$b" ] || { err "$TARGET/$b not found — build first, or drop --no-build"; exit 1; }
done

section "Installing files"
install -Dm0755 "$TARGET/tailtoss"    "$BIN_DIR/tailtoss"
install -Dm0755 "$TARGET/tailtoss-ui" "$BIN_DIR/tailtoss-ui"
ok "binaries -> $BIN_DIR"

install -Dm0644 "$REPO_DIR/resources/tailtoss.svg"          "$ICON_DIR/tailtoss.svg"
install -Dm0644 "$REPO_DIR/resources/tailtoss-symbolic.svg" "$ICON_DIR/tailtoss-symbolic.svg"
ok "icons -> $ICON_DIR"

mkdir -p "$APP_DIR"
sed "s|@BIN@|$BIN_DIR|" "$REPO_DIR/resources/$APP_ID.desktop.in" > "$APP_DIR/$APP_ID.desktop"
chmod 0644 "$APP_DIR/$APP_ID.desktop"
ok "desktop entry -> $APP_DIR"

install -Dm0644 "$REPO_DIR/resources/$APP_ID.metainfo.xml" "$METAINFO_DIR/$APP_ID.metainfo.xml"
ok "metainfo -> $METAINFO_DIR"

# D-Bus activation, so the tray can raise an already-open window (Wayland needs an
# activation token, which only a real activation provides).
mkdir -p "$DBUS_DIR"
sed "s|@BIN@|$BIN_DIR/tailtoss-ui|" "$REPO_DIR/resources/$APP_ID.service.in" > "$DBUS_DIR/$APP_ID.service"
chmod 0644 "$DBUS_DIR/$APP_ID.service"
ok "dbus activation -> $DBUS_DIR"

mkdir -p "$CONFIG_DIR"
if [ -f "$CONFIG_DIR/config.toml" ]; then
    ok "config kept (already exists)"
else
    install -Dm0644 "$REPO_DIR/resources/config.example.toml" "$CONFIG_DIR/config.toml"
    ok "config -> $CONFIG_DIR/config.toml"
fi

RECV_DIR="$(sed -n 's/^ *dir *= *"\(.*\)" *$/\1/p' "$CONFIG_DIR/config.toml" | head -1)"
RECV_DIR="${RECV_DIR/#\~/$HOME}"
RECV_DIR="${RECV_DIR:-$HOME/Downloads/Taildrop}"
mkdir -p "$RECV_DIR"
ok "receive directory: $RECV_DIR"

command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APP_DIR" 2>/dev/null || true
command -v gtk-update-icon-cache  >/dev/null 2>&1 && gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true

section "Services"
# Without this the units inherit no Wayland/D-Bus environment.
systemctl --user import-environment WAYLAND_DISPLAY DISPLAY XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS XDG_CURRENT_DESKTOP 2>/dev/null || true

install -Dm0644 "$REPO_DIR/resources/tailtoss-recv.service"   "$SERVICE_DIR/tailtoss-recv.service"
install -Dm0644 "$REPO_DIR/resources/tailtoss-daemon.service" "$SERVICE_DIR/tailtoss-daemon.service"
systemctl --user daemon-reload 2>/dev/null || true

if [ "$DO_RECV" = "1" ]; then
    systemctl --user enable --now tailtoss-recv.service 2>/dev/null \
        && ok "tailtoss-recv.service enabled" \
        || warn "could not enable tailtoss-recv.service (see: journalctl --user -u tailtoss-recv)"
    if command -v loginctl >/dev/null 2>&1 && [ "$(loginctl show-user "$USER" -p Linger --value 2>/dev/null)" != "yes" ]; then
        warn "linger is off: files will only arrive while you are logged in."
        warn "  enable with: sudo loginctl enable-linger $USER"
    else
        ok "linger is on — files arrive even when logged out"
    fi
else
    warn "receiver not enabled (--no-recv)"
fi

case "$DAEMON_MODE" in
    autostart)
        mkdir -p "$AUTOSTART_DIR"
        sed "s|@BIN@|$BIN_DIR|" "$REPO_DIR/resources/$APP_ID.daemon.desktop.in" > "$AUTOSTART_DIR/$APP_ID.daemon.desktop"
        chmod 0644 "$AUTOSTART_DIR/$APP_ID.daemon.desktop"
        systemctl --user disable --now tailtoss-daemon.service 2>/dev/null || true
        # daemon-reload re-runs the xdg autostart generator, so the unit exists now
        # rather than only after the next login.
        systemctl --user daemon-reload 2>/dev/null || true
        if systemctl --user cat "app-$APP_ID.daemon@autostart.service" >/dev/null 2>&1; then
            ok "tray/clipboard daemon starts at login (autostart entry)"
        else
            warn "the autostart entry did not produce a unit; check 'Exec=' in $AUTOSTART_DIR/$APP_ID.daemon.desktop"
        fi
        ;;
    service)
        rm -f "$AUTOSTART_DIR/$APP_ID.daemon.desktop"
        systemctl --user enable --now tailtoss-daemon.service 2>/dev/null \
            && ok "tailtoss-daemon.service enabled" \
            || warn "could not enable tailtoss-daemon.service"
        ;;
    none)
        warn "tray/clipboard daemon not enabled (--no-daemon)"
        ;;
esac

section "Done"
case ":$PATH:" in
    *":$BIN_DIR:"*) ok "$BIN_DIR is on PATH" ;;
    *) warn "$BIN_DIR is not on PATH — add it to your shell profile" ;;
esac
[ "$DO_DAEMON" = "1" ] && [ "$DAEMON_MODE" = "autostart" ] && \
    printf '  Start the tray now with: %stailtoss daemon &%s\n' "$c_bold" "$c_reset"
cat <<NEXT

  Check everything:   tailtoss doctor
  List devices:       tailtoss devices
  Pick a default:     tailtoss set-default <device>
  Bind a shortcut:    ./install.sh --shortcuts

NEXT
