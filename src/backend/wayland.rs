//! Wayland backend.
//!
//! Connection, capability check, and idle sensing are implemented.
//! [`WaylandBackend::new`] opens the display, verifies the required globals,
//! and arms an `ext-idle-notify-v1` notification at the configured idle-reset
//! threshold; [`idle_ms`](WaylandBackend::idle_ms) pumps the event queue and
//! reports the idle state to the shared `ActivityCounter`.
//! [`run_break`](WaylandBackend::run_break) is still a stub.
//!
//! Selection is gated (see [`super::select`]) so X11 — which works under
//! XWayland too — stays the default until this can actually present a break.
//!
//! Remaining work, niri first (Wayland has no portable input grab, so the
//! overlay/block tier is per-compositor; see README "Known limitations"):
//!   * overlay — a `wlr-layer-shell` surface on the overlay layer covering
//!     every output, rendering the existing [`crate::countdown::glyphs`] table
//!     to a `softbuffer` pixel buffer.
//!   * block   — layer-shell exclusive keyboard interactivity for the
//!     cooperative tier; an optional evdev `EVIOCGRAB` (`--hard-grab`) for a
//!     compositor-agnostic hard block.

use std::collections::HashSet;
use std::error::Error;

use wayland_client::globals::{registry_queue_init, GlobalList, GlobalListContents};
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_output::WlOutput, wl_registry, wl_seat::WlSeat, wl_shm::WlShm,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::ZwlrLayerShellV1;

use crate::settings::Settings;

use super::{Backend, BreakSpec};

/// Uniform error for the not-yet-built operations, pointing at the escape
/// hatch so a user who lands here by accident knows what to do.
fn unimplemented(what: &str) -> Box<dyn Error> {
    format!(
        "the Wayland backend is not implemented yet ({what}); \
         run under X11/XWayland or set BRK_BACKEND=x11"
    )
    .into()
}

/// Dispatch target for the event queue. Holds the idle flag the idle
/// notification toggles; the overlay step will grow it with the layer
/// surface and keyboard-focus state.
#[derive(Default)]
struct State {
    /// `true` between an `idled` and the following `resumed` event — i.e. the
    /// seat has been inactive for at least the configured threshold.
    idle: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _state: &mut Self,
        _registry: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        // Globals are enumerated up-front by registry_queue_init; we don't
        // (yet) track hotplugged seats/outputs after that initial roundtrip.
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        state: &mut Self,
        _notification: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => state.idle = true,
            ext_idle_notification_v1::Event::Resumed => state.idle = false,
            _ => {}
        }
    }
}

// The idle notifier and seat emit nothing we care about (the notifier has no
// events; seat capability/name events are irrelevant here).
wayland_client::delegate_noop!(State: ExtIdleNotifierV1);
wayland_client::delegate_noop!(State: ignore WlSeat);

// Live now: queue, state, idle_threshold_ms, escape_label. The rest are held
// for the overlay step (conn, globals, qh) or to keep their Wayland objects
// alive for the connection's lifetime (seat, notifier, notification).
#[allow(dead_code)]
pub struct WaylandBackend {
    conn: Connection,
    globals: GlobalList,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    seat: WlSeat,
    notifier: ExtIdleNotifierV1,
    notification: ExtIdleNotificationV1,
    /// Threshold mirrored from `idle_reset_secs`; reported by `idle_ms` when
    /// the seat is idle so `ActivityCounter` resets at the same point it would
    /// under X11.
    idle_threshold_ms: u32,
    /// Escape-key description for the startup log. The Wayland keyboard (and
    /// thus whether the key resolves on the active layout) isn't open yet, so
    /// for now this is just the configured name.
    escape_label: String,
}

impl WaylandBackend {
    pub fn new(settings: &Settings) -> Result<Self, Box<dyn Error>> {
        let conn = Connection::connect_to_env()
            .map_err(|e| format!("cannot connect to the Wayland display: {e}"))?;

        let (globals, mut queue) = registry_queue_init::<State>(&conn)
            .map_err(|e| format!("Wayland registry initialization failed: {e}"))?;

        require_globals(&globals)?;

        let qh = queue.handle();

        // First advertised seat. brk assumes a single seat; a multi-seat
        // setup would idle-track only the first one.
        let seat: WlSeat = globals
            .bind(&qh, 1..=WlSeat::interface().version, ())
            .map_err(|e| format!("failed to bind wl_seat: {e}"))?;
        let notifier: ExtIdleNotifierV1 = globals
            .bind(&qh, 1..=2, ())
            .map_err(|e| format!("failed to bind ext_idle_notifier_v1: {e}"))?;

        let idle_threshold_ms = settings.idle_reset_secs.saturating_mul(1000);

        // Prefer the v2 input-idle notification: it ignores idle inhibitors,
        // so it tracks raw keyboard/pointer input the way XScreenSaver's
        // ms_since_user_input does. Fall back to the v1 request otherwise.
        let notification = if notifier.version() >= 2 {
            notifier.get_input_idle_notification(idle_threshold_ms, &seat, &qh, ())
        } else {
            notifier.get_idle_notification(idle_threshold_ms, &seat, &qh, ())
        };

        let mut state = State::default();
        // Flush the bind + notification requests and surface any protocol
        // error here rather than on the first idle_ms call.
        queue
            .roundtrip(&mut state)
            .map_err(|e| format!("Wayland initial roundtrip failed: {e}"))?;

        let escape_label = if settings.escape.is_enabled() {
            settings.escape.key_name.clone()
        } else {
            "disabled".to_string()
        };

        Ok(Self {
            conn,
            globals,
            queue,
            qh,
            state,
            seat,
            notifier,
            notification,
            idle_threshold_ms,
            escape_label,
        })
    }
}

/// Confirm the compositor advertises every global brk relies on, naming the
/// missing ones (with a hint for the usual culprit) when it doesn't.
fn require_globals(globals: &GlobalList) -> Result<(), Box<dyn Error>> {
    let present: HashSet<String> = globals
        .contents()
        .with_list(|list| list.iter().map(|g| g.interface.clone()).collect());

    // (interface name, human label for the error). Interface names come from
    // the generated proxies so they can't drift from what we actually bind.
    let required: [(&str, &str); 6] = [
        (WlCompositor::interface().name, "wl_compositor"),
        (WlShm::interface().name, "wl_shm"),
        (WlSeat::interface().name, "wl_seat"),
        (WlOutput::interface().name, "wl_output"),
        (
            ExtIdleNotifierV1::interface().name,
            "ext-idle-notify-v1 (idle detection)",
        ),
        (
            ZwlrLayerShellV1::interface().name,
            "wlr-layer-shell (break overlay; not available on GNOME)",
        ),
    ];

    let missing: Vec<&str> = required
        .iter()
        .filter(|(iface, _)| !present.contains(*iface))
        .map(|&(_, label)| label)
        .collect();

    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "this compositor is missing Wayland globals brk needs: {}",
            missing.join(", ")
        )
        .into())
    }
}

impl Backend for WaylandBackend {
    fn idle_ms(&mut self) -> Result<u32, Box<dyn Error>> {
        // Drain idle/resume events the compositor has sent since the last
        // tick. A roundtrip once per second is cheap and guarantees we see
        // any state change before reporting.
        self.queue
            .roundtrip(&mut self.state)
            .map_err(|e| format!("Wayland idle event dispatch failed: {e}"))?;

        // ext-idle-notify is edge-triggered, so we report a thresholded value
        // rather than a true elapsed time: past the threshold once idled,
        // zero otherwise. ActivityCounter only compares against the threshold,
        // so this drives it exactly as XScreenSaver's ms_since_user_input did.
        Ok(if self.state.idle {
            self.idle_threshold_ms
        } else {
            0
        })
    }

    fn run_break(&mut self, _spec: &BreakSpec) -> Result<(), Box<dyn Error>> {
        // TODO: bind layer-shell + compositor + shm, present the overlay,
        // render the countdown, block input for the duration, and return on
        // timer/escape/webhook.
        Err(unimplemented("break overlay"))
    }

    fn escape_label(&self) -> &str {
        &self.escape_label
    }
}
