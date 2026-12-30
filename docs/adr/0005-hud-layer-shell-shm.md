# Waveform HUD with layer-shell and software SHM

During recording we wanted a lightweight, real-time waveform HUD with no heavy
graphics dependencies. It is implemented as a native Wayland overlay using
`wlr-layer-shell-unstable-v1` (XML vendored in `protocols/`, with the
`xdg_popup` protocol only as a reference type) and SHM buffers created with
`memfd` and `mmap`, drawn in software on a service thread. Audio is not
duplicated or written to disk: the `pw-record` reader thread sends only RMS in
20 ms frames, and the HUD computes the history with smoothing and automatic gain.

The surface sits on the overlay layer with an empty input region and
`keyboard_interactivity = none`, so it never steals focus or clicks; it appears
during Recording and Streaming (during streaming the bottom strip also shows
the pending text) and is destroyed when capture ends. If there is no Wayland
connection or the compositor does not support layer-shell, a warning is logged
and dictation keeps working. Rejected alternatives: GTK/`gtk-layer-shell` (conflicts
with ADR 0004 and the lightweight rule), delegating to noctalia/quickshell (couples
Palique to a specific shell), and drawing in the SNI tray (not a HUD and would
depend on the host). The cost is maintaining the Wayland/poll loop and rasterizing
the pill and bars with basic antialiasing.
