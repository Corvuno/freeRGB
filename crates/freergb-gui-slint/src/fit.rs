//! Keeps the window on small screens. The system opens it in its preferred size
//! even where that is larger than the screen, which would put the buttons at the
//! bottom out of reach.

use slint::winit_030::{winit::dpi::LogicalSize, WinitWindowAccessor};
use slint::ComponentHandle;

/// Room for the title bar and the taskbar, in logical pixels.
const BARS: f64 = 80.0;

fn too_large(window: LogicalSize<f64>, screen: LogicalSize<f64>) -> bool {
    window.width > screen.width || window.height + BARS > screen.height
}

/// Fills the screen once the window is there, if its size does not fit.
pub fn watch(ui: &crate::ui::AppWindow) -> Result<(), slint::EventLoopError> {
    let weak = ui.as_weak();
    slint::spawn_local(async move {
        let Some(ui) = weak.upgrade() else { return };
        let Ok(window) = ui.window().winit_window().await else {
            return;
        };
        let Some(screen) = window.current_monitor() else {
            return;
        };
        let scale = screen.scale_factor();
        if too_large(
            window.inner_size().to_logical(scale),
            screen.size().to_logical(scale),
        ) {
            ui.window().set_maximized(true);
        }
    })
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_window_that_does_not_fit_fills_the_screen() {
        let window = LogicalSize::new(1280.0, 820.0);
        let screen = |width: f64, height: f64, scale: f64| {
            too_large(window, LogicalSize::new(width / scale, height / scale))
        };
        assert!(!screen(1920.0, 1080.0, 1.0));
        assert!(!screen(2560.0, 1440.0, 1.5));
        assert!(screen(1920.0, 1080.0, 1.25));
        assert!(screen(1366.0, 768.0, 1.0));
        assert!(screen(1024.0, 768.0, 1.0));
    }
}
