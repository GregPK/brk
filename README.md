# brk

```text
             ___
          .-'   '-.
  _______/_________\_______
       ~    ~~~    ~
          ~~   ~~
```

`brk` is a forced-break timer for Linux/X11. It pauses keyboard and mouse
input and shows a sunset in the terminal. A break can end on a timer or
wait for a webhook to report that a task is done.

![The brk sunset above a progress bar that shows 20%, 40%, 60%, and 80% in sequence.](docs/img/webhook-demo.gif)

## Quick start

You'll need an X11 session with the XScreenSaver extension, `xterm`, and
`curl`. Stop any running `brk` monitor before trying the demo.

In the first terminal, build `brk` with Cargo and start the monitor with one
fixed task. If you have the release archive, skip the build and use `./brk`
in place of `./target/release/brk` in both terminals. `-c /dev/null` runs
the demo with defaults and the flags below.

```sh
cargo build --release --locked
./target/release/brk monitor -c /dev/null --condition-only --webhook-port 18765 \
    --webhook 'stretch:Stretch your shoulders'
```

In a second terminal in the same directory, paste the whole block before
the break grabs input. The first four requests update the progress bar.
The last request ends the break.

```sh
./target/release/brk break &&
  sleep 2 &&
  curl -fsS --retry 3 --retry-connrefused --data-binary stretch \
    'http://127.0.0.1:18765/?progress=20' &&
  sleep 3 &&
  curl -fsS --data-binary stretch 'http://127.0.0.1:18765/?progress=40' &&
  sleep 3 &&
  curl -fsS --data-binary stretch 'http://127.0.0.1:18765/?progress=60' &&
  sleep 3 &&
  curl -fsS --data-binary stretch 'http://127.0.0.1:18765/?progress=80' &&
  sleep 3 &&
  curl -fsS --data-binary stretch 'http://127.0.0.1:18765/?progress=100'
```

Press F9 to leave the break early. Press Ctrl+C in the first terminal to
stop the demo monitor after the break.

## Usage

Install the binary if you want to run `brk` from your PATH.

```sh
install -Dm755 target/release/brk ~/.local/bin/brk
```

```
brk monitor
```

Check the running monitor's phase and progress from another shell.

```
brk status
```

Ask the running monitor to start a break.

```
brk break
```

Manual breaks use the same duration, message and webhook selection, and
cleanup as scheduled breaks. They bypass blackout windows and commands.

Use shorter timings to try a break without waiting 30 minutes.

```
brk monitor --idle-reset-secs 10 --activity-secs 20 --break-secs 10
```

### Monitor options

| flag                | default | meaning                                      |
| ------------------- | ------- | -------------------------------------------- |
| [`--idle-reset-secs`](#verify-the-monitor) | =break-secs | inactivity that resets the activity counter (defaults to the break length) |
| [`--activity-secs`](#verify-the-monitor) | 1800 | continuous activity that triggers a break |
| [`--break-secs`](#verify-the-monitor) | 300 | length of the break |
| [`--condition-only`](#condition-only-breaks) | false | wait for the webhook with the timer hidden. Uses the timer if no usable condition is available |
| [`--message-cmd CMD`](#showing-a-suggested-activity) | *unset* | shell command whose first stdout line is shown as an optional suggested activity |
| [`--reduced-motion`](#reduced-motion) | false | turn off the sunset shimmer, star twinkle, and sun pulsing and slow the condition spinner |
| [`--escape-key KEY`](#escape-key) | F9 | key that ends any break immediately. Set to `none` to disable it |
| [`--blackout WINDOWS`](#blackout-windows) | *none* | local-time `HH:MM-HH:MM` windows (comma-separated, repeatable) where breaks are suppressed |
| [`--blackout-cmd CMD`](#blackout-commands) | *unset* | shell command run at each break decision. A nonzero exit status skips the break |
| [`--webhook 'P:M'`](#webhook-completion) | *none* | payload `P` sets the completion condition and message `M` suggests an activity. Repeat the flag to let `brk` pick an entry at random for each break |
| [`--webhook-cmd CMD`](#dynamic-webhooks) | *unset* | shell command that produces webhooks dynamically (one `payload: message` per line on stdout) |
| [`--webhook-port N`](#webhook-listener) | 8765 | port for the webhook HTTP listener |
| [`--webhook-bind IP`](#webhook-listener) | 127.0.0.1 | listener address. Use `0.0.0.0` for access from a trusted LAN |
| [`-c`, `--config-file`](#configuration-file) | `$XDG_CONFIG_HOME/brk/config.toml` if present | load options from a TOML file (CLI overrides values from it) |
| [`--save-config NAME`](#writing-a-config) | — | write command-line options to a new TOML file and exit. Existing files are protected |
| [`--save-config-snapshot NAME`](#saving-a-config-snapshot) | — | write the loaded settings with command-line overrides to a new TOML file and exit. Existing files are protected |

`brk` runs its internal `countdown` subcommand inside `xterm`. The break
screen respects `NO_COLOR`. Unset it to use the lime and gray palette.

### Webhook completion

Each `--webhook` entry pairs a plain-text payload with a message. The break screen
turns `go-outside` into `go outside` for the "Break will end when you …" prompt
and displays the message separately as "Consider doing: …". Send the original
payload as the POST body to `http://127.0.0.1:<port>/` to end the break. Other
payloads get HTTP 200 with the body `ignored`.

```
brk monitor \
    --webhook 'drink-water:Drink some water' \
    --webhook 'stand-up:Stand up and stretch' \
    --webhook-port 8765
```

You can also configure webhooks in TOML.

```toml
webhook-port = 8765

[[webhooks]]
payload = "drink-water"
message = "Drink some water"

[[webhooks]]
payload = "stand-up"
message = "Stand up and stretch"
```

Test from another shell during a break. The first request ends the break if
`drink-water` is the payload `brk` selected.

```
curl --data-binary 'drink-water' http://127.0.0.1:8765/    # ends the break
curl --data-binary 'wrong'        http://127.0.0.1:8765/   # ignored
```

To show a progress bar during the break, send a matching webhook with a
percentage or an increment.

```sh
curl --data-binary 'stand-up' 'http://127.0.0.1:8765/?progress=20'
curl --data-binary 'stand-up' 'http://127.0.0.1:8765/?progress_inc=10'
curl --data-binary 'stand-up' 'http://127.0.0.1:8765/?progress=100'
```

`progress=N` sets the percentage, and `progress_inc=N` adds to the current
percentage for this break. Values from 0 through 99 update the progress bar
and return `progress`. At 100, the break ends and the listener returns
`matched`, the same as a POST with no query parameter. Increments are capped
at 100. If a client retries an increment, `brk` counts it again.

A body that differs from the selected payload gets `ignored`. Malformed,
conflicting, or out-of-range progress parameters get HTTP 400. `brk status`
shows the latest percentage.

#### Dynamic webhooks

Like `--message-cmd` and `--blackout-cmd`, `--webhook-cmd` takes a shell
command. At the start of each break, `brk` reads one `payload: message` entry
per stdout line and splits each line on the first `:`. The command can choose
entries based on the time of day, the current calendar event, or the focused
window.

```
brk monitor --webhook-cmd '
  if [ "$(date +%H)" -lt 12 ]; then
    echo "morning-stretch: Morning stretch"
  else
    echo "afternoon-walk: Take a short walk"
  fi
'
```

Output from `--webhook-cmd` replaces the static `[[webhooks]]` list for that
break. If the command fails, takes more than five seconds, or produces zero
valid entries, `brk` logs a warning and uses the static list. If that list is
empty too, the break runs on the timer.

A non-empty webhook message takes precedence as the suggested activity.
`brk` uses `--message-cmd` if the webhook message is blank or there's no
webhook. Space refreshes suggestions from the command. Webhook suggestions
stay fixed for the break.

#### Condition-only breaks

With `--condition-only`, a break with a usable webhook waits for the matching
POST without a countdown. The configured `--escape-key` still works. If no
webhook is selected or the listener can't bind, `brk` uses the configured
timer to avoid locking input indefinitely.

```
brk monitor --condition-only --webhook 'exercise:Shoulder physio'
```

#### Webhook listener

The HTTP listener runs only during a break. By default it binds to 127.0.0.1
on port 8765. Use `--webhook-port N` to change the port. Set
`--webhook-bind 0.0.0.0` only when devices on a trusted LAN need access.
Anyone who can reach the listener and send the matching payload can end the
break without authenticating.

### Daily "buy-in" break

A buy-in is a condition-only break at the start of the day. The running
monitor uses its usual settings and handles the webhook, suggested activity,
input grab, status updates, and cleanup as it would for any other break.

Set `condition-only = true` in `config.toml` to make every webhook-backed
break untimed.

```toml
condition-only = true

# Optional: require webhook completion instead of retaining the emergency exit.
# escape-key = "none"
```

Configure `[[webhooks]]` or `webhook-cmd` normally. With `condition-only = true`,
a break with a usable webhook waits for the matching payload. If there's no
usable webhook or the listener can't bind, `brk` falls back to `break-secs`
so input can recover when the timer expires. The configured escape key works
unless you disable it.

To run `brk break` every day at 08:00, create
`~/.config/systemd/user/brk-buy-in.service`.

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

Then create `~/.config/systemd/user/brk-buy-in.timer`.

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

Enable the timer and check when it will run next.

```sh
systemctl --user daemon-reload
systemctl --user enable --now brk-buy-in.timer
systemctl --user list-timers brk-buy-in.timer
```

`Persistent=true` requests the buy-in after the next login or wake if 08:00 was
missed. Change `OnCalendar` to define the start of your day. Test the setup
without waiting by running `systemctl --user start brk-buy-in.service`.

A repeat request leaves an active or queued break as it is. Like any manual
`brk break`, the buy-in bypasses blackout windows and `blackout-cmd`.

### Showing a suggested activity

`--message-cmd` runs a shell command at the start of each break and displays
its first non-empty stdout line as "Consider doing: …" below the sunset or
break condition. A non-empty webhook message takes precedence. The break
screen wraps long suggestions.

```
brk monitor --message-cmd ',ni text 2> /dev/null'
brk monitor --message-cmd 'fortune -s'
brk monitor --message-cmd 'cat ~/.current-task'
```

The command runs in `sh -c`, so you can use quoting, pipes, and redirects.
If it takes more than five seconds, `brk` skips the new suggestion.
It inherits the monitor's environment. If systemd starts `brk` and your
script lives in `~/bin`, you may need `Environment=PATH=%h/bin:/usr/local/bin:/usr/bin:/bin`
in the unit file.

Press Space during a break to rerun `--message-cmd` if the suggested task has
changed. `brk` refreshes at most once every 500 ms if you hold the key. It uses
a wave coalesce effect to show the new message. Other keys and clicks briefly
highlight the "input locked" footer. ([tachyonfx](https://github.com/ratatui/tachyonfx))

### Reduced motion

Run `brk monitor --reduced-motion` to keep the sunset still and slow the
spinner on condition-only breaks. To keep this setting across runs, add
`reduced-motion = true` to your config file.

### Escape key

`--escape-key` ends a break immediately, which also comes in handy when
testing settings. It defaults to F9 and accepts function keys (`F1` to `F12`)
and common non-printing keys such as
`Escape`, `Pause`, and `Home`. Set it to `none` to disable it. The footer
names the key if it's enabled and `brk` can find it in your keymap. Choose
another key if your window manager already grabs it.

### Blackout windows

Use `--blackout` to skip automatic breaks during recurring meetings or other
local time windows.

```
brk monitor --blackout 09:30-10:00
brk monitor --blackout 09:30-10:00,16:00-16:15      # comma-separated
brk monitor --blackout 09:30-10:00 --blackout 13:00-13:30   # repeated
```

Times are `HH:MM` in your system's local time zone. If the start is later than
the end, the window crosses midnight, as in `23:30-00:15`. When you reach the
activity threshold during a window, `brk` skips the break and resets the
counter. The skipped break won't pop up when the window ends.

### Blackout commands

Use `--blackout-cmd` to check a calendar or see whether a focus app is running.
`brk` runs the command each time it decides whether to start an automatic
break. Exit 0 allows the break. Any nonzero exit skips it and resets the
activity counter, just like a blackout window. If your check detects a
meeting, have it exit with a nonzero status.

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

The command runs in `sh -c` and inherits the monitor's environment. If `brk`
can't start the command or it takes more than five seconds, the monitor logs
the error and allows the break.

If you set both `--blackout` and `--blackout-cmd`, either can suppress the
break.

## Configuration file

`brk` automatically loads `$XDG_CONFIG_HOME/brk/config.toml` (typically
`~/.config/brk/config.toml`) if it exists. Use `-c` or `--config-file` to load a
different file by path or by shorthand name in the same directory.

```
brk monitor                         # ~/.config/brk/config.toml if present
brk monitor -c long-break           # ~/.config/brk/long-break.toml
brk monitor -c ./local.toml         # explicit relative path
brk monitor -c /etc/brk.toml        # explicit absolute path
```

A bare name without `/` or an extension is shorthand. `brk` uses other
values as paths as written. Command-line flags override file values.

While monitoring, `brk` checks the same config path about once a second.
Changes apply to manual and scheduled breaks. If you edit the file during a
break, the monitor picks up the changes after that break ends. If a reload
fails, the monitor logs the error and keeps its last valid settings.

### Writing a config

`--save-config NAME-OR-PATH` writes the options you passed on the command
line to a new file and exits. It refuses to overwrite an existing file and
resolves shorthand names the same way as `-c`.

```
brk monitor \
    --break-secs 600 --activity-secs 2700 \
    --message-cmd ',ni text 2> /dev/null' \
    --blackout 09:30-10:00 \
    --save-config long-break
```

This writes `~/.config/brk/long-break.toml`. Any setting you leave out will
use the current default when you load the file later.

### Saving a config snapshot

Use `--save-config-snapshot` to save the loaded settings with your
command-line overrides applied.

```
brk monitor -c long-break --break-secs 900 --save-config-snapshot longer
```

This saves the settings from `long-break.toml` with `break-secs = 900`. You
can use it to save the result after trying options with `-c
existing --some-flag …`.
`--save-config` and `--save-config-snapshot` are mutually exclusive.

### File format

TOML keys use kebab case and match the CLI flag names. `brk` reports unknown
keys as errors.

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

The option `--blackout 09:30-10:00,14:00-14:30` replaces the entire `blackout`
list from the file.

## Auto-start (systemd user service)

Create `~/.config/systemd/user/brk.service`.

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

Enable and start the service with `systemctl --user enable --now brk`.

## Verify the monitor

Run with short timings so you can test a full break cycle in under a minute.

```
brk monitor --idle-reset-secs 5 --activity-secs 20 --break-secs 5
```

1. Type or move the mouse for about 10 seconds, stop for more than 5 seconds,
   then resume. The activity counter should restart from zero, delaying the
   break until you've been active for another 20 seconds.
2. Keep typing or moving the mouse for 20 seconds without a pause longer than
   5 seconds. A fullscreen black `xterm` should open with a centered countdown
   and an animated sunset.
3. Before triggering another break, switch to another window, such as a text
   editor. Check that keystrokes and clicks stop reaching it once the break
   starts.
4. Press a key during the break. The "input locked" footer should turn lime
   and return to gray after about 1.5 seconds.
5. Let the countdown reach zero. The `xterm` should close and the monitor
   should start counting activity from zero again.
6. During a break, run `pkill -9 brk` from a separate TTY. Input should return
   immediately because X releases the grab when the client disconnects.

## Known limitations

- Full breaks require X11. Wayland has no global input-grab API, so supporting
  it requires a per-compositor backend or an evdev-based hard block.
  [Wayland (experimental)](#wayland-experimental)
- TTY switching (Ctrl-Alt-F1 through F6) and Magic SysRq still work during a
  break because the kernel handles them below X. `evdev` `EVIOCGRAB` is the
  alternative for a hard input block.
- Compositor-level shortcuts such as `Super+L` may still work because the
  window manager grabs them with higher priority.

## Wayland (experimental)

Use the `BRK_BACKEND` environment variable to try the experimental Wayland
backend or to select X11 explicitly.

```
BRK_BACKEND=wayland brk monitor   # force the Wayland backend
BRK_BACKEND=x11     brk monitor   # force X11 (also the default)
```

Auto-detection picks X11 even in a Wayland session, since `brk` can run
through XWayland. The Wayland backend connects to the compositor and detects
idle time and activity via `ext-idle-notify-v1`. The break overlay needs
`run_break`, which is still unimplemented, and a compositor that supports
`wlr-layer-shell`. Niri, Sway, and Hyprland support it. GNOME lacks that
protocol. Development targets niri first.

To test idle sensing, run `BRK_BACKEND=wayland` with short timings and watch
the log.

```
BRK_BACKEND=wayland brk monitor --idle-reset-secs 5 --activity-secs 10
```

After 5 seconds without input, the log should show the activity counter
resetting. Ten seconds of continuous input should trigger a break attempt
and log "not implemented yet (break overlay)".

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

- [ ] Let webhooks start breaks while the monitor is running.
  - Prefer one HTTP server that runs for the lifetime of the monitor, with
    separate routes to start and complete a break.
  - Use the manual-break path so both triggers handle webhook selection,
    status updates, input grabs, and cleanup the same way.
  - Make repeated start requests idempotent and define responses for an active
    break, a queued request, blackout windows, and backend startup failures.
  - Decide whether remote starts bypass blackouts like `brk break` or need
    an explicit option in the request or config.
  - Require an opt-in secret for non-loopback binds because this endpoint would
    remain reachable whenever the monitor is running.
- [ ] Decide whether the break-screen header needs a byline, and what it should say.
- [x] Port the countdown layout to [ratatui](https://github.com/ratatui/ratatui)
      using layout constraints. Leave the widget rewrite for later.
- [x] Rerun `--message-cmd` on demand during a break (Space by default) so the
      screen can pick up changes during the current break.
- [x] Use [tachyonfx](https://github.com/ratatui/tachyonfx) with the wave
      pattern as the refresh transition for the message block.
- [ ] Run multiple monitors at once, for example to schedule microbreaks and
      longer rest breaks independently.
- [x] Add `brk status` with the running monitor's phase and activity progress.
- [ ] See whether a tray icon can work across window managers and show a
      progress bar or percentage.
- [ ] Option for multi monitor fix
