# Terminal behavior and validation

## Terminal and platform behavior

The VT parser supports cursor positioning, erase/insert operations, ANSI 16/256
and truecolor, Unicode/wide cells, alternate screen buffers, application cursor
keys and bracketed paste. Mouse protocols include X10/VT200, button/any motion,
and SGR/UTF-8 encodings. Escape sequences cannot launch commands or access the
clipboard (OSC 52 remains disabled). Titles are sanitized and bounded. Input uses
a bounded partial-write queue; output reads are bounded per poll.

The mochiOS transport retains the authenticated POSIX launch scope and verified
Capability broker path. Only the PTY slave descriptors are delegated to the child.
The Linux transport uses a real controlling PTY, exact argv and a separate process
session. Neither path fakes a shell. Closing a tab releases its PTY and reaps the
child.

Current boundaries compared with a full Windows Terminal implementation:

- Native starting directories inherit the authenticated POSIX launch scope;
  per-profile starting directories are currently available on Linux only. Use
  `cd` inside the native shell. No process-global chdir workaround is used.
- Resize updates the VT grid and PTY but does not reflow existing wrapped history.
- The text backend does not yet provide italic terminal faces or terminal graphics
  protocols such as Sixel/Kitty. This is not a claim of complete xterm conformance.
- Linux clipboard operations use the existing isolated preview-session clipboard,
  shared with native preview controls, rather than the host desktop clipboard.
- Saved workspace/session restoration, custom keybinding editing and a GPU
  terminal-specific glyph cache are not implemented.

## Validation

Tests cover VT operations, UTF-8/wide cells, alternate screens, search navigation,
escape-sequence isolation, literal arguments, atomic settings writes, partial
input writes, independent tab ownership, native UI keyboard/modal behavior,
paste confirmation and rendering at small/large sizes in both appearances.
Linux tests execute real PTY children to verify working directories, ANSI output,
resize, Ctrl+C, complete output draining, exit status and child cleanup.
