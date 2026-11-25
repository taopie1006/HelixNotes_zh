//! Which of HelixNotes' own window buttons to show. Under a tiling window manager (Hyprland,
//! Sway, i3...) minimize and maximize do nothing: there is no minimized state, and setups like
//! Omarchy ignore maximize requests. Close still works, so only close is kept there.
//!
//! Desktop environments must stay unchanged, so anything but a positive match keeps all three:
//! - `HELIXNOTES_WINDOW_CONTROLS=show|close|hide` overrides detection (for Flatpak:
//!   `flatpak override --user --env=HELIXNOTES_WINDOW_CONTROLS=show com.helixnotes.HelixNotes`).
//! - Otherwise, when `XDG_CURRENT_DESKTOP` is set, it alone decides: a known tiling window manager
//!   shows close only; GNOME, KDE, XFCE, COSMIC and anything unknown keep all three.
//! - Only when no desktop is named do the window managers' own IPC sockets count.

/// `XDG_CURRENT_DESKTOP` entries of tiling window managers (compared case-insensitively).
const TILING_DESKTOPS: &[&str] = &[
    "hyprland",
    "sway",
    "i3",
    "niri",
    "river",
    "bspwm",
    "dwm",
    "dwl",
    "qtile",
    "awesome",
    "xmonad",
    "herbstluftwm",
    "leftwm",
    "spectrwm",
    "miracle-wm",
];

/// Set only inside a running session of that window manager.
const TILING_SOCKETS: &[&str] = &[
    "HYPRLAND_INSTANCE_SIGNATURE",
    "SWAYSOCK",
    "I3SOCK",
    "NIRI_SOCKET",
];

pub const OVERRIDE_VAR: &str = "HELIXNOTES_WINDOW_CONTROLS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowControls {
    /// Minimize, maximize and close.
    All,
    /// Close only.
    Close,
    /// No buttons.
    None,
}

impl WindowControls {
    pub fn as_str(self) -> &'static str {
        match self {
            WindowControls::All => "all",
            WindowControls::Close => "close",
            WindowControls::None => "none",
        }
    }
}

/// The app's own window buttons for this session.
pub fn window_controls() -> WindowControls {
    if cfg!(target_os = "linux") {
        controls_for_env(|name| std::env::var(name).ok())
    } else {
        WindowControls::All
    }
}

/// Pure decision over an environment lookup, so it can be tested on every platform.
pub fn controls_for_env(get: impl Fn(&str) -> Option<String>) -> WindowControls {
    let value = |name: &str| {
        get(name)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    match value(OVERRIDE_VAR)
        .map(|v| v.to_ascii_lowercase())
        .as_deref()
    {
        Some("show" | "all") => return WindowControls::All,
        Some("close") => return WindowControls::Close,
        Some("hide" | "none") => return WindowControls::None,
        _ => {}
    }
    let tiling = match value("XDG_CURRENT_DESKTOP") {
        Some(desktops) => desktops
            .split(':')
            .any(|desktop| TILING_DESKTOPS.contains(&desktop.trim().to_ascii_lowercase().as_str())),
        None => TILING_SOCKETS.iter().any(|name| value(name).is_some()),
    };
    if tiling {
        WindowControls::Close
    } else {
        WindowControls::All
    }
}

#[cfg(test)]
mod tests {
    use super::{controls_for_env, WindowControls};

    fn controls(vars: &[(&str, &str)]) -> WindowControls {
        controls_for_env(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    fn close_only(vars: &[(&str, &str)]) -> bool {
        controls(vars) == WindowControls::Close
    }

    #[test]
    fn tiling_window_managers_keep_only_close() {
        assert!(close_only(&[
            ("XDG_CURRENT_DESKTOP", "Hyprland"),
            ("HYPRLAND_INSTANCE_SIGNATURE", "abc")
        ]));
        assert!(close_only(&[("XDG_CURRENT_DESKTOP", "sway")]));
        assert!(close_only(&[("XDG_CURRENT_DESKTOP", "i3")]));
        assert!(close_only(&[("XDG_CURRENT_DESKTOP", "niri")]));
        assert!(close_only(&[("XDG_CURRENT_DESKTOP", "wlroots:river")]));
    }

    #[test]
    fn desktop_environments_and_unknown_sessions_keep_all_buttons() {
        assert!(!close_only(&[]));
        for desktop in [
            "GNOME",
            "KDE",
            "XFCE",
            "X-Cinnamon",
            "MATE",
            "LXQt",
            "Budgie:GNOME",
            "COSMIC",
            "Pantheon",
            "ubuntu:GNOME",
            "Unity",
            "Deepin",
            "something-new",
        ] {
            assert!(
                !close_only(&[("XDG_CURRENT_DESKTOP", desktop)]),
                "{desktop}"
            );
        }
    }

    #[test]
    fn a_named_desktop_wins_over_leftover_window_manager_sockets() {
        // e.g. I3SOCK exported into the systemd user environment, then logging into GNOME.
        assert!(!close_only(&[
            ("XDG_CURRENT_DESKTOP", "GNOME"),
            ("I3SOCK", "/run/user/1000/i3/ipc")
        ]));
        assert!(!close_only(&[
            ("XDG_CURRENT_DESKTOP", "KDE"),
            ("HYPRLAND_INSTANCE_SIGNATURE", "abc")
        ]));
    }

    #[test]
    fn sockets_count_only_when_no_desktop_is_named() {
        assert!(close_only(&[("SWAYSOCK", "/run/user/1000/sway-ipc.sock")]));
        assert!(close_only(&[("I3SOCK", "/run/user/1000/i3/ipc")]));
        assert!(close_only(&[
            ("XDG_CURRENT_DESKTOP", " "),
            ("NIRI_SOCKET", "/run/user/1000/niri.sock")
        ]));
        assert!(!close_only(&[("SWAYSOCK", "")]));
    }

    #[test]
    fn the_override_wins_both_ways() {
        let hyprland = ("XDG_CURRENT_DESKTOP", "Hyprland");
        let gnome = ("XDG_CURRENT_DESKTOP", "GNOME");
        let set = |v| ("HELIXNOTES_WINDOW_CONTROLS", v);
        assert_eq!(controls(&[hyprland, set("show")]), WindowControls::All);
        assert_eq!(controls(&[hyprland, set("all")]), WindowControls::All);
        assert_eq!(controls(&[hyprland, set("HIDE")]), WindowControls::None);
        assert_eq!(controls(&[hyprland, set("none")]), WindowControls::None);
        assert_eq!(controls(&[gnome, set("close")]), WindowControls::Close);
        assert_eq!(controls(&[gnome, set("hide")]), WindowControls::None);
        // Unknown values fall back to detection.
        assert_eq!(controls(&[hyprland, set("auto")]), WindowControls::Close);
        assert_eq!(controls(&[gnome, set("bogus")]), WindowControls::All);
    }

    #[test]
    fn values_match_the_frontend() {
        assert_eq!(WindowControls::All.as_str(), "all");
        assert_eq!(WindowControls::Close.as_str(), "close");
        assert_eq!(WindowControls::None.as_str(), "none");
    }
}
