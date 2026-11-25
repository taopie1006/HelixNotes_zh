//! Tiling window manager detection, used to hide HelixNotes' own minimize/maximize/close
//! buttons where the window manager arranges and closes windows itself (Hyprland, Sway, i3...).
//!
//! Desktop environments must stay unchanged, so this only answers `true` on a positive match:
//! - `HELIXNOTES_WINDOW_CONTROLS=show|hide` overrides detection (for Flatpak:
//!   `flatpak override --user --env=HELIXNOTES_WINDOW_CONTROLS=show com.helixnotes.HelixNotes`).
//! - Otherwise, when `XDG_CURRENT_DESKTOP` is set, it alone decides: a known tiling window manager
//!   hides the buttons; GNOME, KDE, XFCE, COSMIC and anything unknown keep them.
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

/// Whether the app's own window buttons should be hidden in this session.
pub fn hide_window_controls() -> bool {
    cfg!(target_os = "linux") && hide_for_env(|name| std::env::var(name).ok())
}

/// Pure decision over an environment lookup, so it can be tested on every platform.
pub fn hide_for_env(get: impl Fn(&str) -> Option<String>) -> bool {
    let value = |name: &str| {
        get(name)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    match value(OVERRIDE_VAR)
        .map(|v| v.to_ascii_lowercase())
        .as_deref()
    {
        Some("show") => return false,
        Some("hide") => return true,
        _ => {}
    }
    if let Some(desktops) = value("XDG_CURRENT_DESKTOP") {
        return desktops.split(':').any(|desktop| {
            TILING_DESKTOPS.contains(&desktop.trim().to_ascii_lowercase().as_str())
        });
    }
    TILING_SOCKETS.iter().any(|name| value(name).is_some())
}

#[cfg(test)]
mod tests {
    use super::hide_for_env;

    fn hides(vars: &[(&str, &str)]) -> bool {
        hide_for_env(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn tiling_window_managers_hide_the_buttons() {
        assert!(hides(&[
            ("XDG_CURRENT_DESKTOP", "Hyprland"),
            ("HYPRLAND_INSTANCE_SIGNATURE", "abc")
        ]));
        assert!(hides(&[("XDG_CURRENT_DESKTOP", "sway")]));
        assert!(hides(&[("XDG_CURRENT_DESKTOP", "i3")]));
        assert!(hides(&[("XDG_CURRENT_DESKTOP", "niri")]));
        assert!(hides(&[("XDG_CURRENT_DESKTOP", "wlroots:river")]));
    }

    #[test]
    fn desktop_environments_and_unknown_sessions_keep_the_buttons() {
        assert!(!hides(&[]));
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
            assert!(!hides(&[("XDG_CURRENT_DESKTOP", desktop)]), "{desktop}");
        }
    }

    #[test]
    fn a_named_desktop_wins_over_leftover_window_manager_sockets() {
        // e.g. I3SOCK exported into the systemd user environment, then logging into GNOME.
        assert!(!hides(&[
            ("XDG_CURRENT_DESKTOP", "GNOME"),
            ("I3SOCK", "/run/user/1000/i3/ipc")
        ]));
        assert!(!hides(&[
            ("XDG_CURRENT_DESKTOP", "KDE"),
            ("HYPRLAND_INSTANCE_SIGNATURE", "abc")
        ]));
    }

    #[test]
    fn sockets_count_only_when_no_desktop_is_named() {
        assert!(hides(&[("SWAYSOCK", "/run/user/1000/sway-ipc.sock")]));
        assert!(hides(&[("I3SOCK", "/run/user/1000/i3/ipc")]));
        assert!(hides(&[
            ("XDG_CURRENT_DESKTOP", " "),
            ("NIRI_SOCKET", "/run/user/1000/niri.sock")
        ]));
        assert!(!hides(&[("SWAYSOCK", "")]));
    }

    #[test]
    fn the_override_wins_both_ways() {
        assert!(!hides(&[
            ("XDG_CURRENT_DESKTOP", "Hyprland"),
            ("HELIXNOTES_WINDOW_CONTROLS", "show")
        ]));
        assert!(hides(&[
            ("XDG_CURRENT_DESKTOP", "GNOME"),
            ("HELIXNOTES_WINDOW_CONTROLS", "HIDE")
        ]));
        assert!(hides(&[
            ("XDG_CURRENT_DESKTOP", "Hyprland"),
            ("HELIXNOTES_WINDOW_CONTROLS", "auto")
        ]));
        assert!(!hides(&[
            ("XDG_CURRENT_DESKTOP", "GNOME"),
            ("HELIXNOTES_WINDOW_CONTROLS", "bogus")
        ]));
    }
}
