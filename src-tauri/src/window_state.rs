//! Window geometry restoration guard.
//!
//! `tauri-plugin-window-state` restores the saved position/size and the
//! maximized flag, but it only skips the saved position when the window does not
//! touch any monitor. A display that was removed or rearranged can leave a
//! partially visible window (or one larger than the new work area) stranded
//! off-screen. This plugin runs after the restore hook, clamps the main window
//! into the work area of the monitor it mostly occupies, and only then shows it
//! (the config creates the window hidden so no pre-clamp frame is painted).

use tauri::{Monitor, PhysicalPosition, PhysicalSize, Window, Wry};

/// Registered immediately after `tauri-plugin-window-state`, whose
/// `on_window_ready` hook restores the saved geometry first.
pub fn clamp_plugin() -> tauri::plugin::TauriPlugin<Wry> {
    tauri::plugin::Builder::new("zzmm-window-clamp")
        .on_window_ready(|window| {
            if window.label() != "main" {
                return;
            }

            if let Err(error) = clamp_to_work_area(&window) {
                log::warn!("Could not clamp the main window to a display: {error}");
            }

            // The window starts hidden so the OS never paints the unclamped
            // restored position. Showing it is unconditional: a clamp failure
            // must not leave the app invisible.
            if let Err(error) = window.show() {
                log::warn!("Could not show the main window: {error}");
            }
            let _ = window.set_focus();
        })
        .build()
}

fn overlap_area(
    monitor: &Monitor,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) -> u64 {
    let monitor_position = monitor.position();
    let monitor_size = monitor.size();

    let left = position.x.max(monitor_position.x);
    let top = position.y.max(monitor_position.y);
    let right = (position.x + size.width as i32).min(monitor_position.x + monitor_size.width as i32);
    let bottom =
        (position.y + size.height as i32).min(monitor_position.y + monitor_size.height as i32);

    if right <= left || bottom <= top {
        0
    } else {
        (right - left) as u64 * (bottom - top) as u64
    }
}

/// Keep the whole window inside the current monitor's work area.
///
/// A maximized window is already on-screen, but Windows restores its
/// pre-maximized bounds when the user un-maximizes it. Those bounds come from
/// the saved state and can be off-screen on a changed monitor layout, so the
/// window is un-maximized, clamped, and maximized again. It is still hidden at
/// this point, so the sequence is not visible.
fn clamp_to_work_area(window: &Window<Wry>) -> tauri::Result<()> {
    if window.is_fullscreen()? {
        return Ok(());
    }

    let maximized = window.is_maximized()?;
    if maximized {
        window.unmaximize()?;
    }

    let result = clamp_bounds(window);

    if maximized {
        window.maximize()?;
    }

    result
}

/// Clamp the window's normal (non-maximized) bounds.
fn clamp_bounds(window: &Window<Wry>) -> tauri::Result<()> {
    let position = window.outer_position()?;
    let outer_size = window.outer_size()?;
    let inner_size = window.inner_size()?;
    if outer_size.width == 0 || outer_size.height == 0 {
        return Ok(());
    }

    // The work area bounds the framed window, but `Window::set_size` sets the
    // client (inner) size, so the clamp has to carry the frame delta between the
    // two with it; otherwise an oversized window is shrunk by the frame width and
    // still overlaps the edges of the display.
    let frame_width = outer_size.width.saturating_sub(inner_size.width);
    let frame_height = outer_size.height.saturating_sub(inner_size.height);

    let monitors = window.available_monitors()?;
    if monitors.is_empty() {
        return Ok(());
    }

    // Pick the monitor the window mostly sits on. A window that is fully
    // off-screen (removed monitor) has no overlap and falls back to the primary
    // display, then to the first available one.
    let mut best: Option<&Monitor> = None;
    let mut best_overlap = 0;
    for monitor in &monitors {
        let overlap = overlap_area(monitor, position, outer_size);
        if overlap > best_overlap {
            best_overlap = overlap;
            best = Some(monitor);
        }
    }

    let primary = window.primary_monitor()?;
    let target = best
        .or(primary.as_ref())
        .unwrap_or_else(|| &monitors[0]);

    let work_area = target.work_area();
    let (x, y, width, height) = clamp_rect(
        work_area.position.x,
        work_area.position.y,
        work_area.size.width,
        work_area.size.height,
        position.x,
        position.y,
        inner_size.width,
        inner_size.height,
        frame_width,
        frame_height,
    );

    if width != inner_size.width || height != inner_size.height {
        log::info!(
            "Window client size {}x{} (frame {}x{}) clamped to {}x{} to keep the outer window inside the current display",
            inner_size.width,
            inner_size.height,
            frame_width,
            frame_height,
            width,
            height
        );
        window.set_size(PhysicalSize::new(width, height))?;
    }

    if x != position.x || y != position.y {
        log::info!(
            "Window position ({}, {}) clamped to ({}, {}) for the current display",
            position.x,
            position.y,
            x,
            y
        );
        window.set_position(PhysicalPosition::new(x, y))?;
    }

    Ok(())
}

/// Pure form of the clamp so the off-screen cases can be tested without a real
/// display. `inner_width`/`inner_height` are the client size and `frame_width`/
/// `frame_height` the delta the OS adds around it (`outer_size - inner_size`,
/// measured on the live window). Returns the client `(x, y, width, height)` to
/// apply, where `x`/`y` are the outer position, so that the resulting *outer*
/// rect lies inside the work area.
fn clamp_rect(
    work_x: i32,
    work_y: i32,
    work_width: u32,
    work_height: u32,
    x: i32,
    y: i32,
    inner_width: u32,
    inner_height: u32,
    frame_width: u32,
    frame_height: u32,
) -> (i32, i32, u32, u32) {
    // The work area bounds the framed window, so the client size may only grow
    // until the outer rect reaches it. A frame as large as the work area (or a
    // zero-sized work area from a driver bug) still leaves a positive, if tiny,
    // client area instead of underflowing to zero.
    let width = inner_width.min(work_width.saturating_sub(frame_width).max(1));
    let height = inner_height.min(work_height.saturating_sub(frame_height).max(1));
    let outer_width = width + frame_width;
    let outer_height = height + frame_height;
    let max_x = work_x + work_width.saturating_sub(outer_width) as i32;
    let max_y = work_y + work_height.saturating_sub(outer_height) as i32;

    (
        x.clamp(work_x, max_x.max(work_x)),
        y.clamp(work_y, max_y.max(work_y)),
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::clamp_rect;

    /// The size and position the OS applies around a client rect, so a test can
    /// assert the bound that actually matters: the outer rect stays inside the
    /// work area.
    fn outer_rect(
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        frame: (u32, u32),
    ) -> (i32, i32, u32, u32) {
        (x, y, width + frame.0, height + frame.1)
    }

    #[test]
    fn window_inside_work_area_is_unchanged() {
        assert_eq!(
            clamp_rect(0, 0, 1920, 1040, 100, 80, 1440, 900, 0, 0),
            (100, 80, 1440, 900)
        );
    }

    #[test]
    fn removed_right_hand_monitor_is_pulled_into_view() {
        // Saved at x=2560 on a display that no longer exists.
        assert_eq!(
            clamp_rect(0, 0, 1920, 1040, 2560, 300, 1440, 900, 0, 0),
            (480, 140, 1440, 900)
        );
    }

    #[test]
    fn monitor_left_of_primary_keeps_negative_coordinates() {
        assert_eq!(
            clamp_rect(-1920, -200, 1920, 1040, -3000, -900, 1200, 800, 0, 0),
            (-1920, -200, 1200, 800)
        );
    }

    #[test]
    fn oversized_window_shrinks_into_the_work_area() {
        assert_eq!(
            clamp_rect(0, 0, 1366, 728, 50, 50, 2560, 1440, 0, 0),
            (0, 0, 1366, 728)
        );
    }

    /// A real window is measured through its frame, and only the client size can
    /// be set, so the frame is what an oversized window is shrunk by.
    #[test]
    fn oversized_window_shrinks_by_the_frame_delta() {
        const FRAME: (u32, u32) = (16, 39);

        let clamped = clamp_rect(0, 0, 1920, 1040, 50, 50, 2560, 1440, FRAME.0, FRAME.1);

        assert_eq!(clamped, (0, 0, 1904, 1001));
        assert_eq!(
            outer_rect(clamped.0, clamped.1, clamped.2, clamped.3, FRAME),
            (0, 0, 1920, 1040)
        );
    }

    #[test]
    fn frame_delta_shifts_the_position_bound() {
        const FRAME: (u32, u32) = (16, 39);

        let clamped = clamp_rect(0, 0, 1920, 1040, 4000, 4000, 1900, 1000, FRAME.0, FRAME.1);

        // The outer rect is 1916x1039, so it may only start 4x1 pixels into the work area.
        assert_eq!(clamped, (4, 1, 1900, 1000));
        assert_eq!(
            outer_rect(clamped.0, clamped.1, clamped.2, clamped.3, FRAME),
            (4, 1, 1916, 1039)
        );
    }

    #[test]
    fn fitting_window_keeps_its_client_size_while_the_outer_rect_is_clamped() {
        const FRAME: (u32, u32) = (16, 39);

        let clamped = clamp_rect(0, 0, 1920, 1040, 10, 10, 1900, 1000, FRAME.0, FRAME.1);

        // 1916x1039 of outer window leaves 4x1 pixels before the work area edge.
        assert_eq!(clamped, (4, 1, 1900, 1000));
        assert_eq!(
            outer_rect(clamped.0, clamped.1, clamped.2, clamped.3, FRAME),
            (4, 1, 1916, 1039)
        );
    }

    #[test]
    fn degenerate_work_area_never_underflows() {
        assert_eq!(clamp_rect(0, 0, 0, 0, 10, 10, 800, 600, 0, 0), (0, 0, 1, 1));
    }

    #[test]
    fn frame_larger_than_the_work_area_keeps_a_positive_client_area() {
        assert_eq!(
            clamp_rect(0, 0, 100, 100, 10, 10, 500, 500, 200, 200),
            (0, 0, 1, 1)
        );
    }
}