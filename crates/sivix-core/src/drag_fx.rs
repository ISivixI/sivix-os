//! The animation of an app window while it is being dragged. One setting, chosen in
//! first-run setup and changeable in Settings, kept in `config.json`.

use serde::{Deserialize, Serialize};

/// The aliases are the animations of 0.3.4 and older: each becomes the nearest new one.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DragFx {
    /// The window bends like jelly behind the pointer and wobbles to rest (the default).
    #[default]
    #[serde(alias = "lift", alias = "jelly", alias = "pulse")]
    Wobble,
    /// The window tilts into the direction it moves.
    Lean,
    /// A streak of light in the accent colour follows the window.
    #[serde(alias = "ghost")]
    Comet,
    /// No animation.
    Off,
}

impl DragFx {
    /// Every choice, "no animation" last.
    pub const ALL: [DragFx; 4] = [DragFx::Wobble, DragFx::Lean, DragFx::Comet, DragFx::Off];

    pub fn id(self) -> &'static str {
        match self {
            DragFx::Wobble => "wobble",
            DragFx::Lean => "lean",
            DragFx::Comet => "comet",
            DragFx::Off => "off",
        }
    }

    pub fn from_id(id: &str) -> Option<DragFx> {
        DragFx::ALL.into_iter().find(|f| f.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            DragFx::Wobble => "Wobble",
            DragFx::Lean => "Lean",
            DragFx::Comet => "Comet",
            DragFx::Off => "No animation",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            DragFx::Wobble => "The window bends like jelly as you drag it, then wobbles to rest.",
            DragFx::Lean => "The window tilts into the direction you move, and straightens when you stop.",
            DragFx::Comet => "A streak of light in your accent color follows the window and fades away.",
            DragFx::Off => "Windows move exactly like they do in Windows.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_default_is_wobble() {
        for f in DragFx::ALL {
            assert_eq!(DragFx::from_id(f.id()), Some(f));
            assert_eq!(serde_json::to_string(&f).unwrap(), format!("\"{}\"", f.id()));
        }
        assert_eq!(DragFx::default(), DragFx::Wobble);
    }

    #[test]
    fn older_choices_still_load() {
        for (old, new) in [("lift", DragFx::Wobble), ("jelly", DragFx::Wobble), ("pulse", DragFx::Wobble), ("ghost", DragFx::Comet), ("off", DragFx::Off)] {
            let c: DragFx = serde_json::from_str(&format!("\"{old}\"")).unwrap();
            assert_eq!(c, new);
            assert!(old == "off" || DragFx::from_id(old).is_none(), "{old} is no longer offered");
        }
    }
}
