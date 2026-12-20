# Embedded virtual keyboard injector instead of wtype/ydotool

Cursor insertion had to work without `sudo`, and in the target environment
(niri on Wayland) there was no `wtype` installed, nor did we want to depend on
installing system packages or on `/dev/uinput` (root only). niri exposes
`zwp_virtual_keyboard_manager_v1`, so Palique implements its own protocol client
with `wayland-client` and an ephemeral XKB keymap, equivalent to `wtype`.
Rejected alternatives: invoking `wtype` (external dependency requiring
installation with `sudo`), `ydotool`/`dotool` (need access to `/dev/uinput` via
udev rule and group, with `sudo`), or limiting ourselves to the clipboard (does
not satisfy "insert at the cursor position"). If the compositor does not support
the protocol or insertion fails, it automatically falls back to the clipboard
with a notification.
