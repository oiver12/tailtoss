# tailtoss

An AirDrop-like companion for **Tailscale Taildrop** on **Pop!_OS 24.04 / COSMIC**.

Drop files on a window, send your clipboard with a keyboard shortcut, and have incoming
clipboard text land straight in your local clipboard.

Tailscale does all the networking. tailtoss adds **no transport, relay, discovery or
queueing** of its own — it is a friendly shell around three commands:

| What | Command underneath |
|---|---|
| Send | `tailscale file cp <path> <target>:` |
| Receive | `tailscale file get --loop --conflict=rename <dir>` |
| Devices | `tailscale status --json` |

## Features

- **Window** with a send zone — drop files on it, click it to pick some, or press **Ctrl+V** to send whatever is on the clipboard — a device list with online indicators, and recent transfers.
- **Tray icon** (StatusNotifierItem) with quick clipboard sends and a target picker.
- **Clipboard → device**: text becomes a `.clip.txt`, images become a `.png`.
- **Two-way clipboard sync**: an incoming `*.clip.txt` is copied into your clipboard automatically.
- **CLI subcommands** for COSMIC keyboard shortcuts, working with no window and no daemon.
- **Fails fast.** Never hangs, never queues — see [Why it fails fast](#why-it-fails-fast).

## Requirements

- Tailscale, installed and logged in (`tailscale up`). tailtoss assumes it is already set up.
- A Wayland session. There is no X11 support, by design.
- `wl-clipboard` (`wl-paste` / `wl-copy`) recommended; there is an in-process fallback.
- Rust (stable) to build.

You do **not** need root: `tailscale file cp/get` works as your user as long as you are the
Tailscale operator (`tailscale set --operator=$USER`, usually already done at install).

## Install

```bash
git clone <this repo> ~/projects/tailtoss
cd ~/projects/tailtoss
./install.sh
```

That builds in release mode and installs, all under `$HOME`:

| Path | What |
|---|---|
| `~/.local/bin/tailtoss`, `~/.local/bin/tailtoss-ui` | the two binaries |
| `~/.local/share/icons/hicolor/scalable/apps/tailtoss*.svg` | tray and app icon |
| `~/.local/share/applications/com.github.oliver.tailtoss.desktop` | launcher entry |
| `~/.local/share/metainfo/com.github.oliver.tailtoss.metainfo.xml` | AppStream metadata |
| `~/.config/systemd/user/tailtoss-recv.service` | the Taildrop receiver |
| `~/.config/systemd/user/tailtoss-daemon.service` | tray + clipboard sync (optional, see below) |
| `~/.config/autostart/com.github.oliver.tailtoss.daemon.desktop` | starts the tray at login |
| `~/.config/tailtoss/config.toml` | your settings (never overwritten) |

Options: `--debug`, `--no-build`, `--service`, `--no-daemon`, `--no-recv`, `--shortcuts`.

Then check everything:

```bash
tailtoss doctor
```

Uninstall with `just uninstall` (the recipe is the authoritative list of what was installed).

### Receiving while logged out

The receiver runs as a **systemd user service** wanted by `default.target`, so with
lingering enabled it keeps accepting files even when you are not logged in:

```bash
sudo loginctl enable-linger $USER
systemctl --user status tailtoss-recv
```

Without linger, files only arrive while you are logged in. Taildrop holds them in the
inbox until `tailscale file get` runs, so nothing is lost either way.

### Tray: autostart or systemd?

By default the tray/clipboard daemon starts from an **autostart .desktop** entry, because
it needs a graphical session. `./install.sh --service` uses the systemd unit instead
(`ConditionEnvironment=WAYLAND_DISPLAY`, so it skips cleanly under linger). The installer
enables exactly one of the two, never both.

## Keyboard shortcuts

Wayland does not let an application grab global hotkeys, so COSMIC owns the binding and
simply runs a command. The CLI is built for this: it needs no window and no daemon.

**Settings → Keyboard → Shortcuts → Custom → Add shortcut**, with the command:

| Command | Does |
|---|---|
| `tailtoss send-clipboard` | clipboard text → `.clip.txt` → default device |
| `tailtoss send-image` | clipboard image → `.png` → default device |
| `tailtoss send-last` | re-send the last file |
| `tailtoss ui` | open (or focus) the window |

Equivalently, edit `~/.config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom`
(`just shortcuts` prints this):

```ron
(modifiers: [Super, Shift], key: "v", description: Some("tailtoss: send clipboard text")): Spawn("tailtoss send-clipboard"),
(modifiers: [Super, Shift], key: "i", description: Some("tailtoss: send clipboard image")): Spawn("tailtoss send-image"),
```

If a binding with arguments does not take, point it at a one-line wrapper script in
`~/.local/bin` instead.

**No default device?** The shortcut has no terminal to prompt in, so tailtoss posts a
notification with one button per online device (COSMIC supports notification actions).
Set a default to skip that: `tailtoss set-default <device>`.

## CLI

```
tailtoss send-file <paths...> [--to <device>] [--name <n>]
tailtoss send-clipboard [--to <device>]
tailtoss send-image     [--to <device>]
tailtoss send-last      [--to <device>]
tailtoss devices [--json]
tailtoss set-default <device>
tailtoss daemon        # tray + receive watcher
tailtoss recv          # the Taildrop receiver (what the systemd unit runs)
tailtoss ui            # open/focus the window
tailtoss doctor        # check the whole environment
tailtoss clip-debug [--image]   # what is actually on the clipboard
```

`--to` accepts a hostname, a MagicDNS name or a `100.x` address, case-insensitively.

Exit codes, so scripts can branch: `3` tailscale missing, `4` not running/logged out,
`5` unknown or ambiguous device, `6` target offline, `7` clipboard problem, `8` timeout,
`9` transfer failed, `1` anything else.

## Configuration

`~/.config/tailtoss/config.toml`, created on first install and fully commented. Your
comments and formatting survive changes made from the tray or the window.

| Key | Default | Meaning |
|---|---|---|
| `general.default_device` | `""` | Where sends go. Empty = use the only online peer, else prompt. |
| `general.tailscale_bin` | `""` | Override the `tailscale` binary. Empty = search PATH. |
| `general.notifications` | `"auto"` | `auto` / `always` / `never`. |
| `send.verify_target` | `true` | Check `file cp --targets` before sending. |
| `send.stall_timeout_secs` | `20` | Abort if a transfer produces no output for this long. |
| `send.total_timeout_secs` | `0` | Hard cap. `0` = auto: `max(120s, size / 200 KiB/s)`. |
| `send.progress_interval_ms` | `250` | Progress repaint interval; `0` disables. |
| `send.clip_text_name` | `"tailtoss-{ts}.clip.txt"` | Name for clipboard text. Keep `.clip.txt`. |
| `send.clip_image_name` | `"tailtoss-{ts}.png"` | Name for clipboard images. |
| `send.large_file_warn_mib` | `512` | Confirm in the window above this size. `0` = never. |
| `receive.dir` | `"~/Downloads/Taildrop"` | Where incoming files land. |
| `receive.conflict` | `"rename"` | `skip` / `overwrite` / `rename`. |
| `receive.clip_suffix` | `".clip.txt"` | Marker that means "put this in my clipboard". |
| `receive.max_clip_bytes` | `1048576` | Never auto-copy anything larger. |
| `receive.delete_clip_files` | `true` | Delete the clip file after copying it. |
| `receive.notify` | `true` | Notify on every received file. |
| `clipboard.backend` | `"auto"` | `auto` / `wl-paste` / `native`. |
| `clipboard.timeout_secs` | `5` | Clipboard read/write timeout. |
| `tray.enabled` | `true` | Register the tray icon at all. |
| `tray.refresh_secs` | `15` | Device-list refresh in the tray. |
| `tray.icon` | `"tailtoss"` | Tray icon name. |
| `ui.refresh_secs` | `5` | Device-list refresh in the window. |
| `ui.history_rows` | `20` | Transfers shown in the window. |
| `ui.sticky_target` | `true` | Remember the last device used. |

Both processes read this file directly; there is no IPC between them. History is an
append-only JSONL log at `~/.local/share/tailtoss/history.jsonl`.

## The clipboard marker convention

A file named `*.clip.txt` (configurable) means *"this is clipboard text"*. On arrival,
tailtoss copies its contents into your clipboard, notifies you, and deletes the file.
`tailtoss send-clipboard` names its payload that way, so two machines running tailtoss
get clipboard sharing in both directions. Any other file just notifies, with a working
**Open folder** button.

To send text *without* it hijacking the other side's clipboard, send it as a file, or
change `send.clip_text_name` to something not ending in the marker.

## Why it fails fast

`tailscale file cp` to an **offline** peer does not error — it blocks indefinitely
(verified on Tailscale 1.98.10: the hostname, the MagicDNS name and the `100.x` address
all hang until killed). Taildrop has no store-and-forward, so waiting is pointless.

tailtoss therefore refuses locally, in about 9 ms, before spawning anything:

```console
$ tailtoss send-file notes.md --to pop-os
tailtoss: pop-os is offline (last seen 2026-08-12 08:24)
  Taildrop has no store-and-forward: the device must be online.
$ echo $?
6
```

Two further guards cover a peer that drops mid-transfer: a **stall timer** (no output for
`stall_timeout_secs`) and a **total timeout** that scales with payload size. On either,
the whole process group is terminated, so nothing is left running.

Targets are addressed by **Tailscale IP** rather than MagicDNS name, so sending does not
depend on DNS being healthy.

## Troubleshooting

**The tray icon is missing.** First check the daemon is actually running:
`tailtoss doctor` reports it. Autostart entries are turned into systemd units very early,
before your session's PATH is available, which is why the installed entry uses an
absolute `Exec=` path — if you hand-edit it to a bare `tailtoss`, the entry is silently
skipped and nothing starts. Then check the Status Area applet is on your panel, and
`busctl --user list | grep StatusNotifier`.

**The tray icon is there but blank.** The panel recolours `-symbolic` icons to its own
foreground; a non-symbolic icon keeps its own colours and can vanish against the panel.
`tray.icon` should normally be `tailtoss-symbolic`. tailtoss keeps
its item registered across panel restarts, and *the window and CLI work regardless* —
the tray is a convenience, never the only path.

**"the clipboard is empty" when something is clearly copied.** Run `tailtoss clip-debug`
to see the MIME types actually on offer. Wayland clipboards belong to the source
application: if it has exited, the content is gone unless a clipboard manager kept it.

**Nothing arrives.** `systemctl --user status tailtoss-recv`, then `tailtoss doctor`.
Files sit in the Taildrop inbox until the receiver runs, so they are not lost.

**Opening the window does nothing / hangs.** The app is deliberately *not*
`DBusActivatable`, and no D-Bus service file is installed. Making it activatable
deadlocks it: dbus-daemon starts `tailtoss-ui` to acquire the name, while libcosmic's
single-instance check asks D-Bus about that same name and waits for the activation it is
itself meant to complete. If an old `~/.local/share/dbus-1/services/com.github.oliver.tailtoss.service`
is still around, delete it (a re-run of `./install.sh` does this for you).

**The window opens but does not come to the front.** Wayland only lets a window raise
itself with an activation token, and a plain spawn has none. The window is opened, just
possibly behind others.

## Development

```bash
just build          # or: just release
just test
just check          # fmt + clippy
just daemon         # run the tray from the source tree
just ui
```

### Testing without a second device

Taildrop cannot send to yourself (`tailscale file cp --targets` never lists your own
machine), so a mock stands in for `tailscale`:

```bash
just fake-devices               # a peer appears online
just fake-send /etc/hostname    # a real transfer through the mock
just fake-clipboard
just fake-hang                  # must abort on the stall timer, not hang
```

The **receive** half needs no mock at all — drop a file into the receive directory and
the real code path runs:

```bash
printf 'hello' > /tmp/x.clip.txt && mv /tmp/x.clip.txt ~/Downloads/Taildrop/
wl-paste        # -> hello
```

### Architecture

Two binaries over a shared core, so the tray can never take down the rest:

- `crates/core` — config, tailscale wrapper, clipboard, notifications, history. No GUI, no tray.
- `crates/cli` → `tailtoss` — the CLI, the tray daemon and the receiver. Never links libcosmic,
  so shortcut-bound commands start instantly and cannot be broken by a GUI fault.
- `crates/ui` → `tailtoss-ui` — the libcosmic window.

They share no IPC: each shells out to `tailscale` itself (`status --json` costs ~9 ms),
reads the same TOML config, and appends to the same JSONL history.

## Licence

MIT.
