# Troubleshooting

Start with `tailtoss doctor` — it checks the whole environment (tailscale present and
logged in, the receiver, the daemon, the clipboard, the receive directory) and says which
part is unhappy.

## The tray icon is missing

First check the daemon is actually running: `tailtoss doctor` reports it. Autostart
entries are turned into systemd units very early, before your session's PATH is
available, which is why the installed entry uses an absolute `Exec=` path — if you
hand-edit it to a bare `tailtoss`, the entry is silently skipped and nothing starts.
Then check the Status Area applet is on your panel, and
`busctl --user list | grep StatusNotifier`.

## The tray icon is there but blank

The panel recolours `-symbolic` icons to its own foreground; a non-symbolic icon keeps its
own colours and can vanish against the panel. `tray.icon` should normally be
`tailtoss-symbolic`. tailtoss keeps its item registered across panel restarts, and *the
window and CLI work regardless* — the tray is a convenience, never the only path.

## "the clipboard is empty" when something is clearly copied

Run `tailtoss clip-debug` to see the MIME types actually on offer. Wayland clipboards
belong to the source application: if it has exited, the content is gone unless a clipboard
manager kept it.

## Nothing arrives

`systemctl --user status tailtoss-recv`, then `tailtoss doctor`. Files sit in the Taildrop
inbox until the receiver runs, so they are not lost.

## Opening the window does nothing / hangs

The app is deliberately *not* `DBusActivatable`, and no D-Bus service file is installed.
Making it activatable deadlocks it: dbus-daemon starts `tailtoss-ui` to acquire the name,
while libcosmic's single-instance check asks D-Bus about that same name and waits for the
activation it is itself meant to complete. If an old
`~/.local/share/dbus-1/services/com.github.oliver.tailtoss.service` is still around,
delete it (a re-run of `./install.sh` does this for you).

## The window opens but does not come to the front

Wayland only lets a window raise itself with an activation token, and a plain spawn has
none. The window is opened, just possibly behind others.

## A send to an offline device

That is refused on purpose, in about 9 ms:

```console
$ tailtoss send-file notes.md --to pop-os
tailtoss: pop-os is offline (last seen 2026-08-12 08:24)
  Taildrop has no store-and-forward: the device must be online.
$ echo $?
6
```

`tailscale file cp` to an offline peer does not error — it blocks indefinitely (verified
on Tailscale 1.98.10: the hostname, the MagicDNS name and the `100.x` address all hang
until killed). Taildrop has no store-and-forward, so waiting is pointless.

Two further guards cover a peer that drops mid-transfer: a **stall timer** (no output for
`send.stall_timeout_secs`) and a **total timeout** that scales with payload size. On
either, the whole process group is terminated, so nothing is left running.

## Exit codes

So scripts can branch:

| Code | Meaning |
|---|---|
| `3` | tailscale missing |
| `4` | not running / logged out |
| `5` | unknown or ambiguous device |
| `6` | target offline |
| `7` | clipboard problem |
| `8` | timeout |
| `9` | transfer failed |
| `1` | anything else |
