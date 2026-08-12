# tailtoss — common tasks

bin_dir      := env('HOME') / '.local/bin'
icon_dir     := env('HOME') / '.local/share/icons/hicolor/scalable/apps'
app_dir      := env('HOME') / '.local/share/applications'
metainfo_dir := env('HOME') / '.local/share/metainfo'
service_dir  := env('HOME') / '.config/systemd/user'
autostart    := env('HOME') / '.config/autostart'
config_dir   := env('HOME') / '.config/tailtoss'
app_id       := 'com.github.oliver.tailtoss'
dbus_dir     := env('HOME') / '.local/share/dbus-1/services'
fake         := justfile_directory() / 'tests/fixtures/fake-tailscale'

default: build

build:
    cargo build --workspace

release:
    cargo build --release --workspace

test:
    cargo test --workspace

check:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings

install:
    ./install.sh

# Run the pieces from the source tree, without installing.
daemon:
    RUST_LOG=info cargo run -p tailtoss -- daemon

ui:
    cargo run -p tailtoss-ui

doctor:
    cargo run -p tailtoss -- doctor

devices:
    cargo run -p tailtoss -- devices

restart:
    systemctl --user restart tailtoss-daemon.service tailtoss-recv.service

stop:
    systemctl --user stop tailtoss-daemon.service tailtoss-recv.service

logs:
    journalctl --user -u tailtoss-daemon -u tailtoss-recv -f

# Print the COSMIC custom-shortcut snippet.
shortcuts:
    @cat resources/shortcuts.ron.snippet

# --- Verification against the mock, so the send path can be exercised with no peer ---

fake-devices:
    TAILTOSS_TAILSCALE_BIN={{fake}} cargo run -q -p tailtoss -- devices

fake-send PATH:
    TAILTOSS_TAILSCALE_BIN={{fake}} cargo run -q -p tailtoss -- send-file {{PATH}} --to pop-os

fake-clipboard:
    TAILTOSS_TAILSCALE_BIN={{fake}} cargo run -q -p tailtoss -- send-clipboard --to pop-os

# Must abort on the stall timer instead of hanging.
fake-hang:
    -TAILTOSS_TAILSCALE_BIN={{fake}} FAKE_HANG=1 cargo run -q -p tailtoss -- send-file /etc/hostname --to pop-os

# The authoritative inventory of everything install.sh creates.
uninstall:
    -systemctl --user disable --now tailtoss-recv.service tailtoss-daemon.service
    rm -f {{service_dir}}/tailtoss-recv.service {{service_dir}}/tailtoss-daemon.service
    rm -f {{autostart}}/{{app_id}}.daemon.desktop
    rm -f {{bin_dir}}/tailtoss {{bin_dir}}/tailtoss-ui
    rm -f {{icon_dir}}/tailtoss.svg {{icon_dir}}/tailtoss-symbolic.svg
    rm -f {{app_dir}}/{{app_id}}.desktop
    rm -f {{metainfo_dir}}/{{app_id}}.metainfo.xml
    rm -f {{dbus_dir}}/{{app_id}}.service
    -systemctl --user daemon-reload
    @echo "Config kept at {{config_dir}} — remove it by hand if you want a clean slate."
