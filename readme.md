# Terminal

A native AppCore/ViewKit terminal workspace for mochiOS. Tabs
own independent PTYs; shell output is interpreted by a bounded VT screen rather
than stripped into a text log. The interface uses the system's existing omochi
controls, symbols, typography and surfaces.

Open Terminal from `mmake ui` for the Linux desktop preview. `mmake ui-check`
builds the preview applications without starting the desktop. `mmake terminal`
builds the native application.

## Administrator commands

For a command such as `sudo pkg list`, check the executable and arguments
and look for **Protected input** in the Terminal status bar. Type the
administrator password and press Enter. No characters or dots appear.
Use Tab to change accounts, Ctrl+U to clear the line, and Ctrl+C or Escape
to cancel. Page Up and Page Down navigate long requests. The protected
prompt stays outside the PTY stream and scrollback.

## Everyday use

- **+** beside the tabs starts the default profile. **▼** opens profiles and
  terminal actions. Each tab has a **×** button that closes only that session.
  Closing an inactive tab preserves the active session. Long titles use a measured
  ellipsis and retain their full accessible name.
- **Command palette** in the ▼ menu searches available actions and profiles. Use Up/Down to choose,
  Enter to run, and Escape to dismiss.
- **Find** in the ▼ menu searches literal, case-sensitive text across the bounded scrollback.
  Enter finds the next result; Shift+Enter finds the previous result, with wrapping.
- Drag to select text. Copy preserves the selected text even when output changes.
  Hold Shift to select or scroll locally when a TUI has enabled mouse reporting.
- Multiline pastes require confirmation because a shell may execute their lines.
  Paste input is limited to 60,000 bytes, never silently truncated, and strips
  control characters other than tabs and line breaks. Bracketed paste is used
  when the application requests it.
- Closing a window ends its sessions immediately. Closing an individual split
  pane with a running session asks for confirmation by default. Completed sessions
  remain readable and report their exit code or signal. Output is drained before
  the completion message appears.

- [Keyboard shortcuts and profiles](docs/controls.md)
- [Terminal behavior and validation](docs/terminal.md)
