//! The animation drawn around an app window while it is being dragged. One setting,
//! chosen in first-run setup and changeable in Settings, kept in `config.json`.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DragFx {
    /// A red edge glow and a deeper shadow fade in around the window (the default).
    #[default]
    Lift,
    /// Soft red afterimages trail behind the window and vanish when you stop.
    Ghost,
    /// A springy outline that lags behind the window and wobbles back into place.
    Jelly,
    /// A ring pops out from the window edge, then a red glow follows along beneath it.
    Pulse,
    /// No animation.
    Off,
}

impl DragFx {
    pub const ALL: [DragFx; 5] = [
        DragFx::Lift,
        DragFx::Ghost,
        DragFx::Jelly,
        DragFx::Pulse,
        DragFx::Off,
    ];

    pub fn id(self) -> &'static str {
        match self {
            DragFx::Lift => "lift",
            DragFx::Ghost => "ghost",
            DragFx::Jelly => "jelly",
            DragFx::Pulse => "pulse",
            DragFx::Off => "off",
        }
    }

    pub fn from_id(id: &str) -> Option<DragFx> {
        DragFx::ALL.into_iter().find(|f| f.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            DragFx::Lift => "Lift and glow",
            DragFx::Ghost => "Ghost trail",
            DragFx::Jelly => "Long drift",
            DragFx::Pulse => "Pulse and underglow",
            DragFx::Off => "No animation",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            DragFx::Lift => "A red edge glow and a deeper shadow fade in while you hold a window.",
            DragFx::Ghost => "Soft red afterimages trail behind the window and vanish when you stop.",
            DragFx::Jelly => "The window stretches out behind you as you drag, then glides back with no bounce.",
            DragFx::Pulse => "A ring pops out from the edge, then a red glow follows along beneath.",
            DragFx::Off => "Windows move exactly like they do in Windows.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_default_is_lift() {
        for f in DragFx::ALL {
            assert_eq!(DragFx::from_id(f.id()), Some(f));
        }
        assert_eq!(DragFx::default(), DragFx::Lift);
        let c: DragFx = serde_json::from_str("\"jelly\"").unwrap();
        assert_eq!(c, DragFx::Jelly);
    }
}
