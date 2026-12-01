use super::state::BreakScreenState;

pub const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AmbientState {
    pub frame: u64,
    pub spinner_index: usize,
    pub shimmer_phase: usize,
    pub twinkle_phase: usize,
    pub sun_pulse_phase: usize,
}

impl AmbientState {
    pub fn spinner(&self) -> &'static str {
        SPINNER[self.spinner_index % SPINNER.len()]
    }
}

pub fn update_ambient(ambient: &mut AmbientState, state: &BreakScreenState) {
    ambient.frame = ambient.frame.wrapping_add(1);

    let spinner_stride = if state.reduced_motion { 5 } else { 1 };
    if ambient.frame.is_multiple_of(spinner_stride) {
        ambient.spinner_index = (ambient.spinner_index + 1) % SPINNER.len();
    }

    if state.reduced_motion {
        return;
    }
    if ambient.frame.is_multiple_of(2) {
        ambient.shimmer_phase = (ambient.shimmer_phase + 1) % 4;
    }
    if ambient.frame.is_multiple_of(8) {
        ambient.twinkle_phase = (ambient.twinkle_phase + 1) % 4;
    }
    if ambient.frame.is_multiple_of(12) {
        ambient.sun_pulse_phase = (ambient.sun_pulse_phase + 1) % 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn state(reduced_motion: bool) -> BreakScreenState {
        BreakScreenState {
            timer: Some(Duration::from_secs(10)),
            condition: None,
            webhook_progress: None,
            activity: None,
            reduced_motion,
            input_locked: true,
            escape_key: Some("F9".into()),
            flash: false,
        }
    }

    #[test]
    fn reduced_motion_freezes_scene_animation() {
        let mut ambient = AmbientState::default();
        for _ in 0..20 {
            update_ambient(&mut ambient, &state(true));
        }
        assert_eq!(ambient.shimmer_phase, 0);
        assert_eq!(ambient.twinkle_phase, 0);
        assert_eq!(ambient.sun_pulse_phase, 0);
        assert_ne!(ambient.spinner_index, 0);
    }
}
