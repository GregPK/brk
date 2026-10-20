# `brk` Sunset Break Screen — Ratatui Implementation Brief

## 1. Objective

Implement a full-screen break screen for `brk` using **Ratatui**.

The screen should feel calm, sparse, terminal-native, and visually distinctive. The main visual identity is a minimalist **ASCII sunset landscape** with subtle ambient animation.

The UI must support three content modes:

1. **Timer only**
2. **Break end condition only**
3. **Timer + break end condition**

The timer and break end condition are **not mutually exclusive**.

An optional suggested activity may appear below the break end condition.

## 2. Product Copy

Default content for the target design:

- App label: `brk`
- Left header: `brk` (no byline for now)
- Right header tagline: `pause  breathe  return better`
- Timer example: `00:41`
- Timer subtext:
  - `A SMALL BREAK`
  - `A BRIGHTER YOU`
- Break condition:
  - `Break will end when you go outside.`
- Condition highlight:
  - `go outside`
- Suggested activity:
  - `Consider doing: Shoulder physio`
- Activity highlight:
  - `Shoulder physio`
- Footer left:
  - `input locked`
- Footer right:
  - `F9 end break`

The phrase `Waiting for:` should **not** appear in the user-facing UI.

## 3. Design Principles

### Terminal-first

Use terminal-native rendering only:

- Unicode
- ASCII
- ANSI color through Ratatui styles
- box-drawing characters
- blocks
- braille / spinner glyphs where appropriate

Do not rely on image assets.

### Sparse composition

Use generous negative space.

The screen should not look like a conventional TUI dashboard with many panes, widgets, borders, or menus.

It should feel like the terminal has entered a temporary visual state.

### Calm animation

The scene should always feel alive, even when there is no timer.

Animation should be:

- subtle
- slow
- low-noise
- non-flashy
- comfortable to leave on screen

Avoid rapid blinking or frequent full-scene changes.

### Single accent color

Preferred palette:

- background: black
- primary accent: bright lime green
- secondary accent: muted green
- primary text: light gray / off-white
- dim text: dark gray

Avoid the previous cyan + green + yellow mixture.

## 4. High-Level Screen Layout

Use a vertically centered full-screen layout.

Recommended top-to-bottom structure:

1. Header
2. Optional timer block
3. Sunset scene
4. Break end condition
5. Optional suggested activity
6. Footer

The layout should reflow gracefully depending on whether the timer and/or condition exist.

## 5. Ratatui Layout Strategy

Use a top-level `Layout::vertical` with flexible constraints.

```rust
use ratatui::layout::{Constraint, Layout};

let chunks = Layout::vertical([
    Constraint::Length(2),
    Constraint::Length(timer_height),
    Constraint::Min(scene_min_height),
    Constraint::Length(condition_height),
    Constraint::Length(activity_height),
    Constraint::Length(2),
]).split(frame.area());
```

Do not hardcode one exact terminal size.

Prefer:

- fixed heights for header/footer
- conditional fixed heights for timer/condition/activity
- flexible `Min(...)` for the scene

A helper function should calculate heights based on current screen mode.

## 6. Screen Modes

### Timer only

Show:

- header
- timer
- timer subtext
- sunset scene
- footer

Do not reserve empty vertical space for a missing condition.

### Condition only

Show:

- header
- sunset scene
- break condition with spinner
- optional activity
- footer

Shift the sunset upward slightly if needed.

### Timer + condition

Show:

- header
- timer
- timer subtext
- sunset scene
- condition
- optional activity
- footer

This is the primary full composition.

## 7. Suggested App State

```rust
#[derive(Debug, Clone)]
pub struct BreakScreenState {
    pub timer: Option<Duration>,
    pub condition: Option<ConditionLine>,
    pub activity: Option<ActivityLine>,
    pub reduced_motion: bool,
    pub input_locked: bool,
}

#[derive(Debug, Clone)]
pub struct ConditionLine {
    pub text: String,
    pub highlight: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ActivityLine {
    pub text: String,
    pub highlight: Option<String>,
}
```

Example:

```rust
BreakScreenState {
    timer: Some(Duration::from_secs(41)),
    condition: Some(ConditionLine {
        text: "Break will end when you go outside.".into(),
        highlight: Some("go outside".into()),
    }),
    activity: Some(ActivityLine {
        text: "Consider doing: Shoulder physio".into(),
        highlight: Some("Shoulder physio".into()),
    }),
    reduced_motion: false,
    input_locked: true,
}
```

For webhook-backed breaks, derive these fields as follows:

- humanized webhook payload → `condition` (`go-outside` → `go outside`)
- webhook message → optional `activity`

## 8. Animation State

Keep ambient animation state separate from product state.

```rust
#[derive(Debug, Clone)]
pub struct AmbientState {
    pub frame: u64,
    pub spinner_index: usize,
    pub shimmer_phase: usize,
    pub twinkle_phase: usize,
    pub sun_pulse_phase: usize,
}
```

This separation is important because ambient animation must continue even when no timer is shown.

## 9. Render Loop

Use a low-frequency tick loop.

Recommended target:

- **4–8 FPS**
- e.g. 150–250 ms tick interval

The timer itself only needs to update once per second.

```rust
let tick_rate = Duration::from_millis(200);

loop {
    terminal.draw(|frame| {
        render_break_screen(frame, &state, &ambient);
    })?;

    match next_event(tick_rate)? {
        AppEvent::Tick => {
            update_ambient(&mut ambient, &state);
            update_timer_if_needed(&mut state);
        }
        AppEvent::Key(key) => {
            handle_key(key, &mut state);
        }
    }
}
```

Avoid tying animation speed directly to terminal refresh speed.

## 10. Header

Render a single-line header.

Left:

```text
brk
```

Right:

```text
pause  breathe  return better
```

Use a `Line` with styled `Span`s.

```rust
let left = Line::from(vec![
    Span::styled("brk", Style::default().fg(accent).bold()),
]);
```

Right-align the secondary tagline.

If the terminal is too narrow:

1. hide the right tagline first
2. keep `brk`

## 11. Timer Block

The timer should be the largest text element.

```text
00:41
```

Use the existing big-text rendering system if the app has one. If not, prefer a compact custom glyph renderer.

Below the timer:

```text
A SMALL BREAK
A BRIGHTER YOU
```

Use dim gray, centered alignment, and restrained spacing.

The timer should not flash or animate beyond normal number changes.

## 12. Sunset Scene

The scene is the core visual identity.

It should contain:

- sparse sky stars
- left coastline / ridge
- right coastline / ridge
- horizon
- centered half-sun
- water
- reflected sun below the horizon
- optional small bird-like glyphs

Keep the scene stylistically consistent with the chosen mockup.

## 13. Scene Rendering Architecture

Represent the scene as rows.

```rust
pub struct SceneRow {
    pub spans: Vec<Span<'static>>,
}
```

Or build each row as a `Line`.

Render into a `Paragraph`:

```rust
Paragraph::new(lines)
    .alignment(Alignment::Center)
```

A single vector of `Line`s is sufficient.

## 14. Scene Coordinate System

Build the scene in a logical width independent of terminal width.

```rust
const SCENE_WIDTH: usize = 96;
const SCENE_HEIGHT: usize = 14;
```

Then center the logical scene within the available `Rect`.

If the available width is smaller:

- use a compact scene variant
- do not crop text blindly

## 15. Sunset Shape

The sun should be centered and built from stacked horizontal segments.

```text
        ───────
      ───────────
     ─────────────
    ───────────────
──────── horizon ────────
      ───────────
       ─────────
        ───────
```

Use lime for sun rows.

The horizon should be primarily gray with the sun intersecting it.

## 16. Water Reflection

The reflection sits directly below the sun.

Use staggered broken segments.

```text
        ───────
      ──  ──  ──
       ───────
        ─ ─ ─
         ───
```

The reflection should narrow as it moves downward.

## 17. Ambient Animation

### Spinner

Place a spinner immediately before the break condition.

```text
◌  Break will end when you go outside.
```

Recommended frames:

```rust
const SPINNER: &[&str] = &[
    "⠋", "⠙", "⠹", "⠸",
    "⠼", "⠴", "⠦", "⠧",
    "⠇", "⠏",
];
```

Fallback:

```rust
const SPINNER: &[&str] = &["◐", "◓", "◑", "◒"];
```

Advance around every 150–200 ms.

### Water shimmer

Use 2–4 predefined reflection patterns and switch every 250–400 ms.

Do not move the whole reflection. Only change small local fragments.

### Star twinkles

Define stable star positions and change one or two occasionally between `.`, `·`, and `+`.

Suggested cadence:

- one twinkle event every 1–2 seconds

### Sun pulse

Optional.

Alternate slowly between two close shades of green every 2–3 seconds.

Keep the effect almost imperceptible.

## 18. Reduced Motion

Respect a `reduced_motion` setting.

When enabled:

- spinner may update more slowly
- disable water shimmer
- disable star twinkle
- disable sun pulse
- keep timer updates

## 19. Break Condition Line

Primary line:

```text
Break will end when you go outside.
```

Style:

- sentence body: light gray
- highlighted phrase: bright lime
- spinner: lime
- center aligned

```rust
let line = Line::from(vec![
    Span::styled(spinner, Style::default().fg(accent)),
    Span::raw("  "),
    Span::styled(
        "Break will end when you ",
        Style::default().fg(text),
    ),
    Span::styled(
        "go outside",
        Style::default().fg(accent).bold(),
    ),
    Span::styled(
        ".",
        Style::default().fg(text),
    ),
]);
```

For dynamic text, split the string around `highlight`.

## 20. Highlight Helper

```rust
fn highlighted_line<'a>(
    full_text: &'a str,
    highlight: Option<&'a str>,
    normal_style: Style,
    highlight_style: Style,
) -> Line<'a>
```

Behavior:

- if highlight is present and found, split into before/highlight/after spans
- otherwise render the whole string normally

Use this helper for both condition and activity lines.

## 21. Optional Activity Line

Render immediately under the condition.

```text
Consider doing: Shoulder physio
```

Style:

- `Consider doing:` → dim gray
- `Shoulder physio` → muted or bright lime
- slightly lower contrast than the condition line

Do not add another box or heading.

## 22. Footer

Bottom-left:

```text
input locked
```

Bottom-right:

```text
F9 end break
```

Style:

- `F9` → lime
- rest → dim gray

A subtle horizontal rule above the footer is allowed if the terminal has enough height.

Avoid emoji if cell width is inconsistent.

## 23. Terminal Compatibility

Use Ratatui's standard backend abstraction, preferably `CrosstermBackend`.

Enable:

- alternate screen
- raw mode
- hidden cursor

On exit, always restore:

- cursor visibility
- raw mode
- normal screen

Use guard-style cleanup if possible.

## 24. Resize Handling

Handle terminal resize events.

On resize:

- recompute layout
- recompute scene variant
- do not crash on narrow dimensions

```rust
enum SceneDensity {
    Full,
    Compact,
    Minimal,
}
```

Suggested selection:

```rust
match area.width {
    w if w >= 100 => SceneDensity::Full,
    w if w >= 70 => SceneDensity::Compact,
    _ => SceneDensity::Minimal,
}
```

## 25. Narrow Layout Behavior

Remove decoration in this order:

1. star count
2. bird glyphs
3. cliff detail
4. right header tagline
5. timer subtext
6. large scenic width

Never remove:

- condition line
- timer if present
- footer controls

## 26. Minimum Layout Fallback

```text
brk

00:41

Break will end when you
go outside.

Consider doing:
Shoulder physio

F9 end break
```

No sunset is preferable to a broken sunset.

## 27. Color Definitions

```rust
pub struct BreakTheme {
    pub accent: Color,
    pub accent_muted: Color,
    pub text: Color,
    pub dim: Color,
    pub background: Color,
}
```

Suggested default:

```rust
BreakTheme {
    accent: Color::LightGreen,
    accent_muted: Color::Green,
    text: Color::Gray,
    dim: Color::DarkGray,
    background: Color::Black,
}
```

If truecolor is already supported, use an acid lime around `#9AFF00`, but do not make truecolor mandatory.

## 28. Suggested Module Structure

```text
src/
  break_screen/
    mod.rs
    state.rs
    render.rs
    scene.rs
    animation.rs
    theme.rs
```

Responsibilities:

- `state.rs` — timer, condition, activity, product state
- `render.rs` — layout and all visible regions
- `scene.rs` — ASCII scene data and responsive variants
- `animation.rs` — spinner, shimmer, stars, sun pulse
- `theme.rs` — colors and styles

## 29. Suggested Render API

```rust
pub fn render_break_screen(
    frame: &mut Frame,
    state: &BreakScreenState,
    ambient: &AmbientState,
    theme: &BreakTheme,
)
```

Internal helpers:

```rust
fn render_header(...)
fn render_timer(...)
fn render_scene(...)
fn render_condition(...)
fn render_activity(...)
fn render_footer(...)
```

Keep rendering functions pure where practical.

## 30. Suggested Animation Update API

```rust
pub fn update_ambient(
    ambient: &mut AmbientState,
    state: &BreakScreenState,
)
```

Avoid modifying product state inside scene animation code.

## 31. Timer Formatting

```rust
fn format_duration(duration: Duration) -> String {
    let secs = duration.as_secs();
    let minutes = secs / 60;
    let seconds = secs % 60;
    format!("{minutes:02}:{seconds:02}")
}
```

Keep rendering independent from the eventual over-one-hour formatting decision.

## 32. Input Behavior

The UI should feel locked.

At minimum:

- `F9` → end break
- resize → redraw
- optional emergency quit only if the existing tool already defines one

Ignore unrelated keystrokes and do not visually echo input.

## 33. Cursor

Hide the cursor while the break screen is active.

Restore it on every exit path.

## 34. Flicker Avoidance

Prefer one `terminal.draw(...)` call per tick.

Do not manually clear the terminal between frames.

Ratatui already diffs frames efficiently.

Avoid changing large unrelated sections every frame.

## 35. Performance

Precompute:

- static scene rows
- reflection frame variants
- star positions
- spinner frames

Avoid expensive per-frame random generation.

## 36. Testing

Add tests for:

- highlight splitting
- timer formatting
- scene density breakpoints
- timer-only mode
- condition-only mode
- timer + condition mode
- activity present/absent

Timer formatting cases:

- `0` → `00:00`
- `41` → `00:41`
- `60` → `01:00`
- `3599` → `59:59`

## 37. Snapshot Testing

If supported, render into `TestBackend`.

```rust
use ratatui::backend::TestBackend;
use ratatui::Terminal;

let backend = TestBackend::new(120, 40);
let mut terminal = Terminal::new(backend).unwrap();
```

Snapshot:

- full mode
- timer-only mode
- condition-only mode
- narrow fallback

## 38. Target Visual Composition

```text
brk                                           pause  breathe  return better


                           00:41

                     A SMALL BREAK
                     A BRIGHTER YOU


        .        .                     .                    .

   ~~\_
       \__                                               __/~~
          \__          ------------------------       __/
             \__        ________████_________      __/
                \_______--------████--------______/
                        -------██████-------
                         -----████████-----
                          ---██████████---
                       ------------------------
                    --- --- --- reflection --- ---


                  ◌  Break will end when you go outside.
                     Consider doing: Shoulder physio


input locked                                                  F9 end break
```

This is a composition guide, not literal final ASCII art.

## 39. Acceptance Criteria

- [ ] Built with Ratatui
- [ ] Full-screen terminal mode
- [ ] Timer is optional
- [ ] Break condition is optional
- [ ] Timer and condition can appear together
- [ ] Optional suggested activity supported
- [ ] No user-facing `Waiting for:` heading
- [ ] Sunset scene is recognizable
- [ ] Spinner animates while screen is active
- [ ] Water reflection subtly animates
- [ ] Stars subtly twinkle unless reduced motion is enabled
- [ ] Screen still feels alive with no timer
- [ ] Color palette is primarily black / gray / lime
- [ ] Layout adapts to terminal resizing
- [ ] Narrow fallback remains readable
- [ ] F9 remains clearly discoverable
- [ ] No visible redraw flicker
- [ ] Cursor is hidden during the break and restored on exit
- [ ] Reduced motion mode exists
- [ ] Snapshot or layout tests cover key states

## 40. Implementation Priority

Recommended order:

1. Basic Ratatui full-screen screen
2. Header/footer
3. Timer rendering
4. Condition rendering
5. Optional activity
6. Static sunset scene
7. Spinner animation
8. Water shimmer
9. Star twinkle
10. Responsive scene variants
11. Reduced motion
12. Snapshot tests

Do not start with elaborate animation before the static composition is correct.

## 41. Final Direction for Codex

Implement the `brk` break screen as a **minimal Ratatui full-screen experience centered around a calm ASCII sunset**.

Prioritize:

- readability
- negative space
- one lime accent
- subtle ambient animation
- graceful support for timer-based and condition-based breaks

Primary condition:

> Break will end when you **go outside**.

Optional activity:

> Consider doing: **Shoulder physio**

The screen should remain visually alive even when no timer is present.
