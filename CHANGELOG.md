# Changelog

## 0.1.0

- First release for Linux/X11. `brk` monitors idle time and opens a fullscreen
  terminal break after sustained activity or on demand with `brk break`.
- Breaks can end on a timer or when a local webhook reports completion.
  Webhooks can also update the progress bar and `brk status`.
- Configure blackout windows, an escape key, and suggested activities in TOML.
  The monitor reloads config edits while it runs.
- Shell hooks time out after five seconds. On timeout, a blackout check allows
  the break, the dynamic webhook list falls back to static entries, and a
  suggested activity produces no new text.
- The Wayland backend is experimental and currently supports idle sensing.
