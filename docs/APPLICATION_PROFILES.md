# Profiles by foreground application

Under Profiles → **Automatic switching**, choose **Add program** and pick a running
or installed program, then choose a saved profile and save. A program that is not in
the list appears once it runs, or can be typed as a file name (`game.exe` on
Windows, for example `blender` on Linux). Matching is
case-insensitive, by filename only; different programs with the same filename
share a rule. Paths and wildcards are rejected. At most 64 rules are saved in the
per-user `application-profiles.json` file.

The rules run in the background service (`freergbd`), so they work with the GUI
closed. They are off until you save the first rule in the GUI or switch them on; the service remembers that consent in
`automation.json` and resumes after a restart until you switch it off. Manual
profile loading in the GUI switches them off. The last lighting profile remains
active; there is no automatic restore or fallback profile.

| Session | Support |
| --- | --- |
| Windows | yes |
| Linux, X11 | yes (the window manager and application must set `_NET_ACTIVE_WINDOW` / `_NET_WM_PID`) |
| Linux, KDE Plasma on Wayland | yes, through KWin (Plasma 5.27 and 6) |
| Linux, other Wayland desktops | no; the GUI and `automation.get` say why |

On Plasma the service loads a small script into KWin through its documented
[scripting interface](https://develop.kde.org/docs/plasma/kwin/api/). It reports the
process ids of the focused and the open windows over the session bus, nothing else.
It is loaded only while rules are on or the program list is open, and removed again
afterwards and at exit. GNOME offers this only to its own extensions.

The service needs the desktop session's `DISPLAY` (and `XAUTHORITY`) on Linux.
Interactive acceptance on a real desktop is still open.

Foreground detection runs in the service at most once a second. The same
executable must be observed for two seconds before choosing its profile. A stable
executable is handled once, so manual adjustments are retained until another
application becomes stable. While a macro is running, selection is deferred.
Missing focus resets the stability timer. Consent and focus are checked again
right before loading.

Only the executable filename is used. There is no activity history, title or path
logging, upload, process launch or keyboard injection.

Tests use simulated executable observations and time. Tests do not inspect real
foreground windows or load profiles into real hardware.
