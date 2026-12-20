# SNI tray over pure D-Bus, no GTK

The tray icon is implemented as a StatusNotifierItem directly on D-Bus with the
`ksni` crate (and `zbus`), instead of `tray-icon`/`libappindicator` with GTK3 or
pystray. Thus the binary does not link GTK or desktop libraries and only depends on
the session D-Bus; noctalia (and any SNI host) registers it in
`org.kde.StatusNotifierWatcher` and consumes the five embedded RGBA icons
(idle, recording, transcribing, ready, error) plus the D-Bus menu. Cost: the
menu and properties are built by hand with `ksni`'s model, without native
widgets.
