# brk

A forced-break activity monitor for Linux/X11. Unlike other break tools,
brk lets you end a break by **completing the task it's nudging you to
do** — verified via a local HTTP POST. Action-gated unlock instead of
forced waiting.

```
brk monitor \
    --webhook 'drink-water:Drink some water' \
    --webhook 'stand-up:Stand up and stretch'
```

After 30 min of continuous keyboard/mouse activity, brk takes over the
screen, picks one webhook at random, humanizes its payload as the highlighted
break-ending condition, and shows its message as a suggested activity under a
5-min countdown. POSTing the matching payload to
`http://127.0.0.1:8765/` ends the break immediately:

```
curl --data-binary 'drink-water' http://127.0.0.1:8765/   # break ends
curl --data-binary 'wrong'       http://127.0.0.1:8765/   # ignored
```

Wire that POST to a phone shortcut, a Home Assistant automation, a
smart-watch button — anything that fires when you've actually done the
thing. The break becomes a verified completion checkpoint instead of five
minutes of forced waiting.

Without any `--webhook`, brk runs as a plain timer-based forced break with
the usual extras (blackout windows, dynamic message sources, an escape
key — see below). 5 min of idle resets the activity counter; any
key/click during a break briefly accents the locked-input indicator.

## Build

```
cargo build --release
install -Dm755 target/release/brk ~/.local/bin/brk
```

Requires: X11 session, `xterm` on `$PATH`, the XScreenSaver X extension
(available on essentially every X server).

## Usage

```
brk monitor
```

Inspect the running monitor's current phase and progress from another shell:

```
brk status
```

Start a break immediately using the running monitor's current configuration:

```
brk break
```

Manual breaks use the same duration, message/webhook selection, and cleanup as
scheduled breaks. They intentionally bypass blackout windows and commands.

Custom timings (useful for verifying behavior without waiting 30 minutes):

```
brk monitor --idle-reset-secs 10 --activity-secs 20 --break-secs 10
```

| flag                | default | meaning                                      |
| ------------------- | ------- | -------------------------------------------- |
| `--idle-reset-secs` | =break-secs | inactivity that resets the activity counter (defaults to the break length) |
| `--activity-secs`   | 1800    | continuous activity that triggers a break    |
| `--break-secs`      | 300     | length of the break                          |
| `--condition-only` | false | for webhook breaks, wait for completion without showing a timer; safely falls back to the timer if no usable condition is available |
| `--message-cmd CMD` | *unset* | shell command whose first stdout line is shown as an optional suggested activity |
| `--reduced-motion` | false | disable sunset shimmer, star twinkle, and sun pulsing; slow the condition spinner |
| `--escape-key KEY`  | F9      | key that ends any break immediately (fallback/dev hatch); `none` to disable |
| `--blackout WINDOWS`| *none*  | local-time `HH:MM-HH:MM` windows (comma-separated, repeatable) where breaks are suppressed |
| `--blackout-cmd CMD`| *unset* | shell command run at each break decision; non-zero exit suppresses the break |
| `--webhook 'P:M'`   | *none*  | webhook entry — payload `P` becomes the end condition; message `M` becomes the suggested activity. Repeatable; one is picked at random per break |
| `--webhook-cmd CMD` | *unset* | shell command that produces webhooks dynamically (one `payload: message` per line on stdout) |
| `--webhook-port N`  | 8765    | port for the webhook HTTP listener |
| `--webhook-bind IP` | 127.0.0.1 | listener address; use `0.0.0.0` for trusted-LAN access |
| `-c`, `--config-file` | `$XDG_CONFIG_HOME/brk/config.toml` if present | load options from a TOML file (CLI overrides values from it) |
| `--save-config NAME` | — | write CLI-supplied options to a new TOML file and exit; refuses to overwrite |
| `--save-config-snapshot NAME` | — | write the *effective* config (loaded file + CLI overrides) and exit; refuses to overwrite |

The `countdown` subcommand is what `brk` re-executes inside `xterm`; you
don't normally invoke it by hand. The screen respects the standard `NO_COLOR`
environment variable; unset it to use the lime/gray palette.

### Webhook completion (the headline feature)

A break can be ended by an external HTTP POST. Each webhook entry pairs a
plaintext **payload** with a **message**. The payload is humanized for the
“Break will end when you …” condition (`go-outside` → `go outside`); the
message is rendered separately as “Consider doing: …”. `brk` listens on
`http://127.0.0.1:<port>/` for a POST whose body matches the original payload.
Matching → break ends; other payloads → 200 with body `ignored`.

```
brk monitor \
    --webhook 'drink-water:Drink some water' \
    --webhook 'stand-up:Stand up and stretch' \
    --webhook-port 8765
```

Or in TOML:

```toml
webhook-port = 8765

[[webhooks]]
payload = "drink-water"
message = "Drink some water"

[[webhooks]]
payload = "stand-up"
message = "Stand up and stretch"
```

Testing from another shell while the break is up:

```
curl --data-binary 'drink-water' http://127.0.0.1:8765/    # ends the break
curl --data-binary 'wrong'        http://127.0.0.1:8765/   # ignored
```

**Progress updates.** A matching webhook can report an absolute percentage or
add to the current percentage. Either form keeps the break open and adds a
progress bar to the break screen:

```sh
curl --data-binary 'stand-up' 'http://127.0.0.1:8765/?progress=20'
curl --data-binary 'stand-up' 'http://127.0.0.1:8765/?progress_inc=10'
curl --data-binary 'stand-up' 'http://127.0.0.1:8765/?progress=100'
```

`progress=N` sets the percentage, while `progress_inc=N` adds to the value
already received during this break. Results from 0 through 99 update the
display and return `progress`; reaching 100 completes the break and returns
`matched`, just like posting the payload without a query parameter. Increments
saturate at 100 and are intentionally non-idempotent: if an external system
retries the same request, it is counted again.

The body must still match the selected webhook payload. A mismatched body
returns `ignored`; malformed, conflicting, or out-of-range progress parameters
return HTTP 400. The latest percentage is also shown by `brk status`.

**Dynamic webhooks via `--webhook-cmd`.** Mirrors `--message-cmd` /
`--blackout-cmd`: `brk` runs the command at the start of each break and reads
`payload: message` lines from its stdout (one per line, split on the first
`:`). Use this when the right (payload, message) depends on context — current
calendar event, focused window, etc.

```
brk monitor --webhook-cmd '
  if [ "$(date +%H)" -lt 12 ]; then
    echo "morning-stretch: Morning stretch"
  else
    echo "afternoon-walk: Take a short walk"
  fi
'
```

When `--webhook-cmd` is set, its stdout replaces the static `[[webhooks]]`
list for that break. On cmd failure or empty/all-malformed output, `brk`
logs a warning and falls back to the static list (timer-only if neither
yields any).

When a webhook and `--message-cmd` are both active, a non-empty webhook message
wins as the suggested activity. `--message-cmd` is used only when the webhook
message is blank, or when there is no webhook. SPACE refreshes command-sourced
activities; webhook activities remain fixed for that break. The timer and
`--escape-key` still end the break normally unless `--condition-only` is set.

With `--condition-only`, a usable webhook is the only normal completion path;
the configured escape key remains available. If no webhook is selected or the
listener cannot bind, brk keeps the configured timer so a configuration failure
cannot leave an indefinite lock.

```
brk monitor --condition-only --webhook 'exercise:Shoulder physio'
```

The HTTP listener binds to **127.0.0.1 by default**. Set `--webhook-bind
0.0.0.0` only when trusted-LAN devices need access. There is no auth; the
matching payload is the security model. The listener exists only during a break.

### Daily “buy-in” break

A buy-in is an ordinary condition-only break requested at the beginning of the
day. It uses the running monitor's normal webhook selection, suggested activity,
input grabbing, status publication, and cleanup. There is no separate buy-in
configuration to keep in sync.

First make every webhook-backed break untimed in `config.toml`:

```toml
condition-only = true

# Optional: require webhook completion instead of retaining the emergency exit.
# escape-key = "none"
```

Configure `[[webhooks]]` or `webhook-cmd` normally. With `condition-only = true`,
a break that has a usable webhook stays open until its matching payload arrives.
If no usable webhook is available or the listener cannot bind, brk deliberately
falls back to `break-secs` rather than risk an indefinite lock. The configured
escape key also remains an exit path unless it is disabled.

`brk break` already requests a break using that configuration. To request one
every day at 08:00, create `~/.config/systemd/user/brk-buy-in.service`:

```ini
[Unit]
Description=Start the daily brk buy-in
Requires=brk.service
After=brk.service

[Service]
Type=oneshot
ExecStart=%h/.local/bin/brk break
# Covers the short startup race when a missed timer starts brk at login.
Restart=on-failure
RestartSec=2s
```

Then create `~/.config/systemd/user/brk-buy-in.timer`:

```ini
[Unit]
Description=Start the brk buy-in at the beginning of the day

[Timer]
OnCalendar=*-*-* 08:00:00
Persistent=true
Unit=brk-buy-in.service

[Install]
WantedBy=timers.target
```

Enable the timer and inspect its next run:

```sh
systemctl --user daemon-reload
systemctl --user enable --now brk-buy-in.timer
systemctl --user list-timers brk-buy-in.timer
```

`Persistent=true` requests the buy-in after the next login or wake if 08:00 was
missed. Change `OnCalendar` to define the start of your day. Test the setup
without waiting by running `systemctl --user start brk-buy-in.service`.

The request is idempotent when a break is active or already queued. Like any
manual `brk break`, a buy-in bypasses blackout windows and `blackout-cmd`; these
normally protect automatically scheduled breaks, not an explicit request.

### Showing a suggested activity

`--message-cmd` runs an arbitrary shell command at the start of each break
and displays its first non-empty stdout line as “Consider doing: …” below the
sunset or break condition. A non-empty webhook message takes precedence; long
output is word-wrapped.

```
brk monitor --message-cmd ',ni text 2> /dev/null'
brk monitor --message-cmd 'fortune -s'
brk monitor --message-cmd 'cat ~/.current-task'
```

The command runs in `sh -c`, so quoting, pipes, and redirects all work.
Note that the command inherits the environment of whatever launched `brk`,
so under systemd you may need `Environment=PATH=%h/bin:/usr/local/bin:/usr/bin:/bin`
in the unit file if your script lives in `~/bin`.

**Manual refresh.** During a break, pressing **SPACE** re-runs `--message-cmd`
and updates the displayed text — useful when your "current task" source changes
mid-break. Other keys/clicks briefly accent the “input locked” footer as usual.
Refreshes are rate-limited to once every 500 ms so holding the key doesn't
spam the shell command. The new message materializes with a wave-pattern
coalesce effect ([tachyonfx](https://github.com/ratatui/tachyonfx)).

**Escape key.** `--escape-key` (default **F9**) ends the current break
immediately — an emergency exit and a convenience while developing/tuning.
Accepts function keys (`F1`–`F12`) and common non-printing keys (`Escape`,
`Pause`, `Home`, …); pass `none` to disable. When enabled and resolvable on
your keymap, the key is named in the footer. Note that if your
window manager already grabs the chosen key it won't reach `brk` — pick
another in that case.

**Blackout windows.** `--blackout` suppresses breaks during one or more
local-time windows — handy for recurring meetings you don't want interrupted:

```
brk monitor --blackout 09:30-10:00
brk monitor --blackout 09:30-10:00,16:00-16:15      # comma-separated
brk monitor --blackout 09:30-10:00 --blackout 13:00-13:30   # repeated
```

Times are `HH:MM` in your system's local timezone. A window where the start is
later than the end is treated as crossing midnight (e.g. `23:30-00:15`). When
the activity threshold is reached inside a window, the break is skipped and the
activity counter is reset, so nothing fires during the window — and no break
pops the instant it ends.

**Calendar-aware blackouts.** `--blackout-cmd` runs an arbitrary shell command
at each break decision. **Exit 0 means "no blackout, go ahead and break"**;
**non-zero means "blackout, suppress this break"** (and reset the counter,
same as a time window). Use it to consult a calendar, check whether a focus
app is running, etc.:

Remember the polarity: the command answers *"is it OK to break right now?"* —
exit **0 means yes (proceed)**, non-zero means no (suppress). So an
"in a meeting" check has to *fail* when you're in a meeting.

```
# Mic idle (= not in a meeting) → exit 0 → OK to break.
# Mic active (= in a meeting)   → exit 1 → suppress.
# Works with PulseAudio and PipeWire's pulse compat layer.
brk monitor --blackout-cmd '[ -z "$(pactl list source-outputs short)" ]'

# Via window titles — leading ! inverts the pipeline:
#   match    → grep exits 0 → ! → 1 → suppress
#   no match → grep exits 1 → ! → 0 → OK to break
brk monitor --blackout-cmd '! wmctrl -l | grep -qi "zoom meeting\|google meet\|microsoft teams"'

# Calendar: suppress when gcalcli reports any event happening right now.
brk monitor --blackout-cmd '! gcalcli agenda --nostarted --military "$(date +%H:%M)" "$(date -d +1min +%H:%M)" | grep -q .'
```

The command runs via `sh -c` and inherits the monitor's environment. It runs
synchronously, so keep it fast (a few seconds at most) — a hanging command
will delay the break decision. If the command fails to spawn at all (e.g. the
script doesn't exist), the error is logged and the break is *not* suppressed,
so a misconfigured command can't silently disable every break.

Both `--blackout` and `--blackout-cmd` can be used together; a break is
suppressed if *either* says so.

## Configuration file

`brk` reads options from a TOML file. By default it looks at
`$XDG_CONFIG_HOME/brk/config.toml` (typically `~/.config/brk/config.toml`) and
silently uses it if present. `-c` / `--config-file` selects a different file —
and accepts a *shorthand name* that resolves under the same directory:

```
brk monitor                         # ~/.config/brk/config.toml if present
brk monitor -c long-break           # ~/.config/brk/long-break.toml
brk monitor -c ./local.toml         # explicit relative path
brk monitor -c /etc/brk.toml        # explicit absolute path
```

A bareword (no `/`, no extension) is treated as a shorthand name; anything
else is used verbatim. **Command-line flags always override file values.**

### Writing a config

`--save-config NAME-OR-PATH` writes whatever options you set on the command
line to a new file and exits. It refuses to overwrite an existing file, and
uses the same shorthand resolution as `-c`:

```
brk monitor \
    --break-secs 600 --activity-secs 2700 \
    --message-cmd ',ni text 2> /dev/null' \
    --blackout 09:30-10:00 \
    --save-config long-break
```

That writes `~/.config/brk/long-break.toml`. Defaults are *not* baked in —
only the values you explicitly passed are saved, so when the project's
defaults evolve you'll pick the new ones up automatically.

If you want to *snapshot* the settings you're currently running with —
loaded file merged with CLI overrides — use `--save-config-snapshot`:

```
brk monitor -c long-break --break-secs 900 --save-config-snapshot longer
```

That writes a file containing everything from `long-break.toml` *plus* the
`break-secs = 900` override. Useful when you've been iterating with `-c
existing --some-flag …` and want to commit the result to a new file.
`--save-config` and `--save-config-snapshot` are mutually exclusive.

### File format

TOML, kebab-case keys matching the CLI flag names. Unknown keys are an
error (catches typos):

```toml
break-secs = 600
activity-secs = 2700
idle-reset-secs = 600      # optional; defaults to break-secs when absent
condition-only = false
message-cmd = ",ni text 2> /dev/null"
reduced-motion = false
escape-key = "F9"          # or "none" to disable
blackout = ["09:30-10:00", "14:00-14:30"]
blackout-cmd = '[ -z "$(pactl list source-outputs short)" ]'
```

For `blackout`, the CLI form `--blackout 09:30-10:00,14:00-14:30` replaces
the file's list entirely (the field doesn't merge — set it in one place).

## Auto-start (systemd user service)

Create `~/.config/systemd/user/brk.service`:

```ini
[Unit]
Description=brk forced-break monitor

[Service]
Environment=DISPLAY=:0
ExecStart=%h/.local/bin/brk monitor
Restart=on-failure

[Install]
WantedBy=default.target
```

Then `systemctl --user enable --now brk`.

## Verification recipe

Run with short timings so you don't wait 30 minutes:

```
brk monitor --idle-reset-secs 5 --activity-secs 20 --break-secs 5
```

1. **Idle reset.** Type/move the mouse for ~10 s, stop completely for >5 s,
   then resume. The 20-second activity counter should restart from 0, so a
   break should NOT trigger at the original 20-second mark.
2. **Break triggers.** Keep typing/moving without pausing >5 s for 20 s
   straight. A fullscreen black `xterm` should appear with a centered
   countdown and animated sunset.
3. **Input is blocked.** Open another window before triggering the break
   (e.g. Alt-Tab to a text editor). When the break fires, keystrokes/clicks
   should not reach that window.
4. **Input feedback.** Press any key during the break. The “input locked”
   footer should turn lime briefly, then return to gray after ~1.5 s.
5. **Crash recovery.** From a separate TTY, `pkill -9 brk` during a break.
   Input should return immediately (X auto-releases grabs when the grabbing
   client disconnects).
6. **Resume.** After the countdown hits 0, the `xterm` should close and
   monitoring should resume from a zeroed activity counter.

## Known limitations

- **X11 only (Wayland is WIP).** Wayland has no global input-grab API;
  supporting it requires a per-compositor backend or an evdev-based hard
  block. An experimental Wayland backend is taking shape — see
  [Wayland (experimental)](#wayland-experimental).
- **Soft grab.** Ctrl-Alt-F1..F6 (TTY switch) and Magic SysRq still work
  during a break — those are handled by the kernel, below X. If you need a
  truly inescapable block, the `evdev` `EVIOCGRAB` path is the alternative.
- **WM hotkeys.** Compositor-level keybindings (e.g. `Super+L`) may still
  fire because the window manager grabs them with higher priority.

## Wayland (experimental)

A Wayland backend is in progress, gated behind the `BRK_BACKEND` env var:

```
BRK_BACKEND=wayland brk monitor   # force the Wayland backend
BRK_BACKEND=x11     brk monitor   # force X11 (also the default)
```

Auto-detection deliberately still picks X11 even under Wayland, since brk
runs fine through XWayland. **What works today:** connecting to the
compositor and idle/activity sensing via `ext-idle-notify-v1`. **What does
not work yet:** the break overlay itself — `run_break` is unimplemented, so
an actual break can't be shown. The overlay will need a compositor that
implements `wlr-layer-shell` (wlroots-based — niri, sway, Hyprland; **not**
GNOME). Development targets niri first.

So `BRK_BACKEND=wayland` currently runs as far as the first break, then
errors out. To sanity-check idle sensing in the meantime, run with short
timings and watch the log:

```
BRK_BACKEND=wayland brk monitor --idle-reset-secs 5 --activity-secs 10
```

Stopping input for 5 s logs an activity-counter reset; 10 s of continuous
input then attempts a break and fails with "not implemented yet (break
overlay)" — which confirms the connection and idle path are working.

## Layout

```
src/
├── main.rs             # subcommand dispatch
├── monitor/            # idle state machine and per-break orchestration
├── backend/            # X11 and experimental Wayland integrations
├── grab.rs             # X11 keyboard+pointer grab with RAII release
└── countdown/          # Ratatui event loop, state, render, scene, animation, theme
```

## TODO

- [ ] Add monitor-lifetime webhook control for starting breaks, not only ending
      active ones:
  - Prefer one long-lived HTTP server with separate start and completion routes
    over competing per-break listeners on the same port.
  - Reuse the manual-break path so webhook-triggered breaks get identical
    selection, status publication, input grabbing, and cleanup behavior.
  - Make repeated start requests idempotent and define responses for an active
    break, a queued request, blackout windows, and backend startup failures.
  - Decide whether remote starts bypass blackouts like `brk break`, or require
    an explicit request/config option to do so.
  - Require an opt-in secret for non-loopback binds because this endpoint would
    remain reachable whenever the monitor is running.
- [ ] Decide whether the break-screen header needs a byline, and what it should say.
- [x] Port the countdown UI to [ratatui](https://github.com/ratatui/ratatui) —
      start by just adopting the layout/constraint pattern (no widget rewrite yet).
- [x] Manual refresh: re-run `--message-cmd` on demand during a break
      (spacebar by default), so updates to the source command propagate without
      waiting for the next break.
- [x] Use [tachyonfx](https://github.com/ratatui/tachyonfx) with the wave
      pattern as the refresh transition for the message block.
- [ ] Make sure we can run several monitors at the same time (ie. micro brea (now)+ rest break (longer rest))
- [x] Add `brk status` with the running monitor's phase and activity progress.
- [ ] Is there a cross WM way to have a tray icon? What would it take to make it dynamic (ie progress bar or percent)
- [ ] Option for multi monitor fix
