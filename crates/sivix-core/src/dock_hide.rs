//! Keeping Mirage's dock out of sight except in the Activities overview. Mirage's window is
//! as large as its monitor and draws the dock along one edge, so it is hidden by moving the
//! whole window past that edge. Pure, so it is tested on any host.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Edge {
    #[default]
    Bottom,
    Left,
    Right,
}

/// The edge the dock is on, from Mirage's config text.
pub fn dock_edge(config: &str) -> Edge {
    let v: Value = serde_json::from_str(config).unwrap_or_default();
    match v["dock"]["position"].as_str() {
        Some("Left") => Edge::Left,
        Some("Right") => Edge::Right,
        _ => Edge::Bottom,
    }
}

/// How much of the screen's bottom the dock takes up, in unscaled pixels, with its icons
/// magnified. Zero for a dock on another edge.
pub fn bottom_height(config: &str) -> f32 {
    if dock_edge(config) != Edge::Bottom {
        return 0.0;
    }
    let v: Value = serde_json::from_str(config).unwrap_or_default();
    let d = &v["dock"];
    // Mirage's own defaults stand in for anything missing.
    let num = |v: &Value, default: f32| v.as_f64().map_or(default, |n| n as f32);
    let icon = num(&d["icon_size"], 50.0);
    let zoom = if d["magnification"].as_bool().unwrap_or(true) { num(&d["magnification_scale"], 1.7).max(1.0) } else { 1.0 };
    let (padding, margin) = (num(&d["padding"], 7.0), num(&d["margin"], 6.0));
    let height = (icon * zoom + padding).max(icon + 2.0 * padding) + margin;
    (height * num(&v["appearance"]["ui_scale"], 1.0)).clamp(0.0, 260.0)
}

/// Mirage's config text with "keep space for the dock" set to `on`, or `None` when it already
/// is (or the text can't be read). A dock that is hidden must not leave an empty strip.
pub fn with_reserved_space(config: &str, on: bool) -> Option<String> {
    let mut v: Value = serde_json::from_str(config).ok()?;
    let general = v
        .as_object_mut()?
        .entry("general")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()?;
    // Mirage keeps the space unless told otherwise.
    if general.get("reserve_space").and_then(Value::as_bool).unwrap_or(true) == on {
        return None;
    }
    general.insert("reserve_space".into(), on.into());
    serde_json::to_string_pretty(&v).ok()
}

/// How far the dock slides before it is taken away, in unscaled pixels.
const SLIDE: f32 = 140.0;

/// How far from its place Mirage's window belongs. `shown` runs from 0 (hidden) to 1.
/// Rectangles are [left, top, right, bottom]; `home` is the dock's monitor, `all` every one.
pub fn offset(edge: Edge, home: [i32; 4], all: &[[i32; 4]], scale: f32, shown: f32) -> (i32, i32) {
    if shown >= 1.0 {
        return (0, 0);
    }
    let (w, h) = (home[2] - home[0], home[3] - home[1]);
    let overlaps = |a0: i32, a1: i32, b0: i32, b1: i32| a0 < b1 && b0 < a1;
    // Another monitor past the dock's edge would show whatever is pushed over it.
    let neighbour = all.iter().filter(|m| **m != home).any(|m| match edge {
        Edge::Bottom => m[3] > home[3] && overlaps(m[0], m[2], home[0], home[2]),
        Edge::Left => m[0] < home[0] && overlaps(m[1], m[3], home[1], home[3]),
        Edge::Right => m[2] > home[2] && overlaps(m[1], m[3], home[1], home[3]),
    });
    let along = |d: i32| match edge {
        Edge::Bottom => (0, d),
        Edge::Left => (-d, 0),
        Edge::Right => (d, 0),
    };
    if neighbour {
        // Clear of every monitor, with no slide.
        let bottom = all.iter().map(|m| m[3]).max().unwrap_or(home[3]);
        return (0, bottom - home[1] + 16);
    }
    if shown <= 0.0 {
        // The whole window goes, not just the dock: Mirage takes clicks far above its dock while
        // the pointer is at the edge. One row stays (the window starts a pixel down), which
        // Mirage never draws or takes clicks in, so Windows keeps the window on its own monitor
        // and at that monitor's scale.
        return along(if edge == Edge::Bottom { h } else { w } - 2);
    }
    let left = 1.0 - shown;
    along((SLIDE * scale * left * left).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: [i32; 4] = [0, 0, 3440, 1440];
    const SECOND: [i32; 4] = [3440, 0, 6000, 1440];

    #[test]
    fn shown_is_home_and_hidden_is_past_the_edge() {
        let all = [WIDE, SECOND];
        assert_eq!(offset(Edge::Bottom, WIDE, &all, 1.0, 1.0), (0, 0));
        assert_eq!(offset(Edge::Bottom, WIDE, &all, 1.0, 0.0), (0, 1438));
        assert_eq!(offset(Edge::Left, WIDE, &all, 1.0, 0.0), (-3438, 0));
    }

    #[test]
    fn it_slides_steadily_into_place() {
        let mut last = i32::MAX;
        for i in 1..=10 {
            let (x, y) = offset(Edge::Bottom, WIDE, &[WIDE, SECOND], 1.25, i as f32 / 10.0);
            assert!(x == 0 && y < last && y >= 0);
            last = y;
        }
        assert_eq!(last, 0);
    }

    #[test]
    fn it_never_shows_up_on_the_next_monitor() {
        let below = [0, 1440, 2560, 2880];
        for shown in [0.0, 0.3, 0.9] {
            let (_, y) = offset(Edge::Bottom, WIDE, &[WIDE, below], 1.0, shown);
            assert!(y >= 2880);
            let (x, y) = offset(Edge::Right, WIDE, &[WIDE, SECOND], 1.0, shown);
            assert!(x == 0 && y >= 1440);
        }
    }

    #[test]
    fn reads_the_edge() {
        assert_eq!(dock_edge(r#"{"dock":{"position":"Left"}}"#), Edge::Left);
        assert_eq!(dock_edge("not json"), Edge::Bottom);
    }

    #[test]
    fn dock_height_counts_magnified_icons() {
        assert_eq!(bottom_height("{}"), 98.0);
        assert_eq!(bottom_height(r#"{"dock":{"magnification":false}}"#), 70.0);
        assert_eq!(bottom_height(r#"{"dock":{"position":"Left"}}"#), 0.0);
        assert_eq!(bottom_height(r#"{"dock":{"magnification":false},"appearance":{"ui_scale":2.0}}"#), 140.0);
    }

    #[test]
    fn reserved_space_changes_only_that() {
        let t = with_reserved_space(r#"{"general":{"hot_corner":"None"},"pins":[1]}"#, false).unwrap();
        let v: Value = serde_json::from_str(&t).unwrap();
        assert_eq!(v["general"]["reserve_space"], false);
        assert_eq!(v["general"]["hot_corner"], "None");
        assert_eq!(v["pins"][0], 1);
        assert_eq!(with_reserved_space(&t, false), None);
        assert!(with_reserved_space(&t, true).is_some());
        assert_eq!(with_reserved_space("{}", true), None);
        assert_eq!(with_reserved_space("broken", false), None);
    }
}
