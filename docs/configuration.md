# Configuration

`~/.config/tailtoss/config.toml`, created on first install and fully commented. Your
comments and formatting survive changes made from the tray or the window, because it is
edited with `toml_edit` rather than rewritten.

Both processes read this file directly; there is no IPC between them.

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
| `tray.icon` | `"tailtoss-symbolic"` | Tray icon name. |
| `ui.refresh_secs` | `5` | Device-list refresh in the window. |
| `ui.history_rows` | `20` | Transfers shown in the window. |
| `ui.sticky_target` | `true` | Remember the last device used. |

History is an append-only JSONL log at `~/.local/share/tailtoss/history.jsonl`, trimmed
to the last 200 entries once it passes 256 KB.

## The clipboard marker convention

A file named `*.clip.txt` (configurable via `receive.clip_suffix`) means *"this is
clipboard text"*. On arrival, tailtoss copies its contents into your clipboard, notifies
you, and deletes the file. `tailtoss send-clipboard` names its payload that way, so two
machines running tailtoss get clipboard sharing in both directions. Any other file just
notifies, with a working **Open folder** button.

To send text *without* it hijacking the other side's clipboard, send it as a file, or
change `send.clip_text_name` to something not ending in the marker.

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

## Receiving while logged out

The receiver runs as a **systemd user service** wanted by `default.target`, so with
lingering enabled it keeps accepting files even when you are not logged in:

```bash
sudo loginctl enable-linger $USER
systemctl --user status tailtoss-recv
```

Without linger, files only arrive while you are logged in. Taildrop holds them in the
inbox until `tailscale file get` runs, so nothing is lost either way.

## Tray: autostart or systemd?

By default the tray/clipboard daemon starts from an **autostart .desktop** entry, because
it needs a graphical session. `./install.sh --service` uses the systemd unit instead
(`ConditionEnvironment=WAYLAND_DISPLAY`, so it skips cleanly under linger). The installer
enables exactly one of the two, never both.
