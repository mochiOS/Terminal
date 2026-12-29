# Keyboard shortcuts and profiles

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+Shift+T | New default-profile tab |
| Ctrl+Shift+W | Close the active split pane or the last pane’s window |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Ctrl+F6 | Move keyboard focus between the shell and the tab strip |
| Tab | Move focus through the tab strip controls |
| Left / Right, Home / End | Focus and select a tab while the tab strip has keyboard focus |
| Enter / Space | Activate the focused tab or button |
| Esc | Return to the shell from the tab strip |
| Ctrl+Shift+PageUp / PageDown | Move tab left / right |
| Ctrl+Shift+P | Commands |
| Ctrl+Shift+F | Find |
| Ctrl+Shift+C / V | Copy / paste |
| Ctrl+Shift+A | Select visible output |
| Ctrl+Shift+K | Clear terminal screen and scrollback |
| Shift+PageUp / PageDown | Scroll one screen |
| Shift+Home / End | Oldest retained output / live output |
| Ctrl++ / Ctrl+- / Ctrl+0 | Increase / decrease / reset text size |
| Ctrl+, | Settings |

Plain Ctrl+C, Ctrl+D, Ctrl+Z, Tab, arrow keys, F1–F12 and Insert remain terminal
input. The developer shortcuts above are reserved by the workspace.

## Settings and profiles

Settings contains text size (10–32 px), System/Light/Dark terminal colors, cursor
shape, scrollback (100–10,000 lines), copy-on-selection and split-pane close confirmation.
Save applies appearance changes; Cancel discards edits. Profile and history-limit
changes apply to new sessions. Text zoom changes the current workspace until a
settings save. Terminal color choices do not change application chrome or OS
colors.

A profile contains a name, absolute executable path, literal arguments and an
optional starting directory. Quoting groups arguments; Terminal performs no
variable expansion, command substitution or shell evaluation. Native executables
still require the existing verified application launcher to authorize them.

Settings are private UTF-8 TOML, validated on load and written with create-new,
0600 permissions and atomic replacement. Invalid settings produce a visible
notice and defaults without overwriting the file. Paths:

- mochiOS: `/libraries/users/<USER>/org.mochios.terminal/settings.toml` (falls back to `/var/config/applications/org.mochios.terminal/users/<USER>/settings.toml` on first read)
- Linux desktop preview: `$MOCHIOS_PREVIEW_CONFIG_ROOT/terminal/settings.toml`
- Standalone Linux: `$XDG_CONFIG_HOME/mochios/terminal/settings.toml`, falling back
  to `$HOME/.config/mochios/terminal/settings.toml`

Limits are 12 profiles, 12 tabs per workspace.
