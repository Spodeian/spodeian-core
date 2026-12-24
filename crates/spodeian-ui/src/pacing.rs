//! Reactive frame pacer for egui desktop, mobile, and web applications.
//!
//! **Stability: Stable** — semver-guaranteed since v1.0
//!
//! Intelligently throttles redraw loops when idle and respects display-Hz / battery-saver
//! caps via [`ReactiveFramePacer::with_max_hz`] and [`ReactiveFramePacer::set_battery_saver`].

use egui::Context;
use std::time::Duration;
// std::time::Instant::now() panics on wasm32-unknown-unknown; web-time reads
// performance.now() there and is std::time::Instant everywhere else.
use web_time::Instant;

/// Reactive repaint manager that paces UI redraws based on user interactions, display Hz, and battery mode.
#[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
#[derive(Debug)]
pub struct ReactiveFramePacer {
    last_activity: Instant,
    active_linger: Duration,
    idle_repaint_interval: Duration,
    min_frame_interval: Option<Duration>,
    battery_saver: bool,
}

impl Default for ReactiveFramePacer {
    fn default() -> Self {
        Self::new(Duration::from_millis(500), Duration::from_secs(1))
    }
}

impl ReactiveFramePacer {
    /// Creates a new frame pacer with explicit active linger and idle intervals.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub fn new(active_linger: Duration, idle_repaint_interval: Duration) -> Self {
        Self {
            last_activity: Instant::now(),
            active_linger,
            idle_repaint_interval,
            min_frame_interval: None,
            battery_saver: false,
        }
    }

    /// Caps active redraw frequency to `max_hz` (e.g., `60.0` matching the display refresh rate).
    #[must_use]
    pub fn with_max_hz(mut self, max_hz: f32) -> Self {
        self.set_max_hz(Some(max_hz));
        self
    }

    /// Updates the display-Hz frame cap (`None` clears the cap).
    pub fn set_max_hz(&mut self, max_hz: Option<f32>) {
        self.min_frame_interval = max_hz
            .filter(|hz| hz.is_finite() && *hz > 1.0)
            .map(|hz| Duration::from_secs_f64(1.0 / f64::from(hz)));
    }

    /// Toggles mobile/battery-saver mode (enforces `30 Hz` cap when enabled unless a tighter cap exists).
    pub const fn set_battery_saver(&mut self, saver: bool) {
        self.battery_saver = saver;
    }

    /// Explicitly signals activity (e.g., streaming network update, tick event).
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    pub fn notify_activity(&mut self) {
        self.last_activity = Instant::now();
    }

    /// Inspects the context input and schedules the appropriate next repaint.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    pub fn pace_frame(&mut self, ctx: &Context, is_animating: bool) {
        // A focused window is not input: counting it kept a focused app redrawing for ever.
        // Gaining focus arrives as an event.
        let has_input = ctx
            .input(|i| !i.raw.events.is_empty() || i.pointer.is_moving() || i.pointer.any_down());

        if has_input || is_animating {
            self.notify_activity();
        }

        let elapsed = self.last_activity.elapsed();
        if elapsed < self.active_linger || is_animating {
            let cap = if self.battery_saver {
                let thirty = Duration::from_secs_f64(1.0 / 30.0);
                Some(self.min_frame_interval.map_or(thirty, |c| c.max(thirty)))
            } else {
                self.min_frame_interval
            };
            match cap {
                Some(interval) => ctx.request_repaint_after(interval),
                None => ctx.request_repaint(),
            }
        } else {
            ctx.request_repaint_after(self.idle_repaint_interval);
        }
    }

    /// Returns true if the pacer is currently in idle low-power mode.
    #[doc = "**Stability: Stable** — semver-guaranteed since v1.0"]
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.last_activity.elapsed() >= self.active_linger
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_focused_window_with_no_input_goes_idle() {
        let ctx = Context::default();
        let mut pacer = ReactiveFramePacer::new(Duration::ZERO, Duration::from_secs(1));
        let focused = egui::RawInput {
            focused: true,
            ..Default::default()
        };
        let mut before = pacer.last_activity;
        let mut output = ctx.run_ui(focused, |ui| {
            before = pacer.last_activity;
            pacer.pace_frame(ui.ctx(), false);
        });
        output.textures_delta.clear();
        assert_eq!(pacer.last_activity, before);
    }

    #[test]
    fn battery_saver_toggles() {
        let mut pacer = ReactiveFramePacer::new(Duration::ZERO, Duration::from_secs(1));
        pacer.set_battery_saver(true);
        assert!(pacer.battery_saver);
        pacer.set_battery_saver(false);
        assert!(!pacer.battery_saver);
    }
}
