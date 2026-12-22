//! When the top bar gets out of the way: which windows take over a whole monitor, and when
//! pushing the pointer against the top edge brings the bar back over a maximized one.

/// How a window takes over its monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cover {
    /// Fills the screen but still has its own title bar: the bar can be called back.
    Maximized,
    /// A game, a video, F11: nothing may appear over it by accident.
    Fullscreen,
}

/// Windows that fill the screen "by hand" can miss its edges by an invisible border.
const NEARLY: i32 = 12;

/// `window` and `monitor` are [left, top, right, bottom]. `busy` is Windows' own word that a
/// full-screen app is in front; Store apps keep their title bar even then.
pub fn classify(window: [i32; 4], monitor: [i32; 4], maximized: bool, title_bar: bool, busy: bool) -> Option<Cover> {
    let within = |slack: i32| {
        window[0] <= monitor[0] + slack
            && window[1] <= monitor[1] + slack
            && window[2] >= monitor[2] - slack
            && window[3] >= monitor[3] - slack
    };
    if maximized && title_bar {
        return Some(if busy && within(2) { Cover::Fullscreen } else { Cover::Maximized });
    }
    if within(2) {
        Some(Cover::Fullscreen)
    } else if maximized {
        Some(Cover::Maximized)
    } else if within(NEARLY) {
        Some(if title_bar { Cover::Maximized } else { Cover::Fullscreen })
    } else {
        None
    }
}

/// Seconds the pointer has to rest against the top edge. Long enough that clicking a browser tab
/// or a close button up there doesn't call the bar.
const DWELL: f64 = 0.45;

/// Brings a hidden bar back while the pointer is at the top edge, then lets it go again.
#[derive(Clone, Copy, Debug, Default)]
pub struct EdgeReveal {
    since: Option<f64>,
    shown: bool,
}

impl EdgeReveal {
    /// `at_edge`: on the monitor's top row. `over_bar`: where the bar is or would be.
    /// `keep`: a menu of the bar is open. `pressed`: a mouse button is down.
    pub fn update(&mut self, now: f64, at_edge: bool, over_bar: bool, keep: bool, pressed: bool) -> bool {
        if self.shown {
            self.shown = over_bar || keep;
            self.since = None;
        } else if at_edge && !pressed {
            let since = *self.since.get_or_insert(now);
            self.shown = now - since >= DWELL;
        } else {
            self.since = None;
        }
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: [i32; 4] = [0, 0, 3440, 1440];

    #[test]
    fn games_and_videos_are_fullscreen() {
        assert_eq!(classify(M, M, false, false, false), Some(Cover::Fullscreen));
        // Remote Desktop, and a game that keeps a title bar just off the screen.
        assert_eq!(classify([0, 0, 3438, 1442], M, false, false, false), Some(Cover::Fullscreen));
        assert_eq!(classify([-8, -31, 3448, 1448], M, false, true, false), Some(Cover::Fullscreen));
        // A Store app's video: maximized with a title bar, but Windows says it's full screen.
        assert_eq!(classify([-8, -8, 3448, 1448], M, true, true, true), Some(Cover::Fullscreen));
    }

    #[test]
    fn maximized_apps_count_too() {
        assert_eq!(classify([-8, -8, 3448, 1448], M, true, true, false), Some(Cover::Maximized));
        // With a dock that keeps room for itself at the bottom.
        assert_eq!(classify([-8, -8, 3448, 1380], M, true, true, false), Some(Cover::Maximized));
        assert_eq!(classify([0, 0, 3440, 1380], M, true, false, false), Some(Cover::Maximized));
        // Stretched to the edges by hand.
        assert_eq!(classify([-7, 4, 3447, 1436], M, false, true, false), Some(Cover::Maximized));
    }

    #[test]
    fn ordinary_and_half_screen_windows_do_not() {
        assert_eq!(classify([516, 5, 1652, 904], M, false, true, false), None);
        assert_eq!(classify([-8, 0, 1728, 1448], M, false, true, false), None);
        assert_eq!(classify([-8, 40, 3448, 1448], M, false, true, false), None);
    }

    #[test]
    fn the_second_monitor_has_its_own_edges() {
        let m = [3440, 0, 6000, 1440];
        assert_eq!(classify(m, m, false, false, false), Some(Cover::Fullscreen));
        assert_eq!(classify([3432, -8, 6008, 1448], m, true, true, false), Some(Cover::Maximized));
    }

    #[test]
    fn the_bar_returns_after_a_rest_at_the_edge() {
        let mut r = EdgeReveal::default();
        assert!(!r.update(0.0, true, true, false, false));
        assert!(!r.update(0.2, true, true, false, false));
        assert!(r.update(0.5, true, true, false, false));
        assert!(r.update(0.6, false, true, false, false), "stays while the pointer is on it");
        assert!(r.update(0.7, false, false, true, false), "and while one of its menus is open");
        assert!(!r.update(0.8, false, false, false, false));
    }

    #[test]
    fn a_click_at_the_edge_does_not_call_it() {
        let mut r = EdgeReveal::default();
        r.update(0.0, true, true, false, false);
        assert!(!r.update(0.3, true, true, false, true));
        assert!(!r.update(0.6, true, true, false, false), "the wait starts again after a click");
        assert!(!r.update(0.7, false, true, false, false));
    }
}
