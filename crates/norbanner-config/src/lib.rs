//! The shell's configuration, `%APPDATA%\Norbanner\shell.json`.
//!
//! Every field has a default and missing fields take it, so a file only has
//! to name what it changes:
//!
//! ```json
//! { "border": { "thickness": 14 }, "bar": { "clock": { "showDate": true } } }
//! ```
//!
//! The running shell watches the file and applies changes live; Settings
//! writes it through [`update`].

use std::{
    env,
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const CURRENT_VERSION: u32 = 4;

/// What the bar's active-window item reads on the bare desktop unless the
/// user picks another [`Bar::default_title`].
pub const DEFAULT_BAR_TITLE: &str = "Norbanner";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("could not access `{path}`")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{path}` is not a valid configuration")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("could not serialize the configuration")]
    Serialize(#[from] serde_json::Error),
}

macro_rules! section {
    ($(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* $field:ident : $ty:ty = $default:expr),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        pub struct $name {
            $($(#[$fmeta])* pub $field: $ty,)*
        }

        impl Default for $name {
            fn default() -> Self {
                Self { $($field: $default,)* }
            }
        }
    };
}

/// One entry of an ordered, switchable list (bar entries, status icons).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

const fn yes() -> bool {
    true
}

/// Swaps where the bar's app icons (`workspaces`) and the app's name
/// (`activeWindow`) sit, whatever edge the bar is on. Returns whether both
/// were there to swap.
pub fn swap_apps_and_name(entries: &mut [Entry]) -> bool {
    let apps = entries.iter().position(|e| e.id == "workspaces");
    let name = entries.iter().position(|e| e.id == "activeWindow");
    match (apps, name) {
        (Some(a), Some(n)) => {
            entries.swap(a, n);
            true
        }
        _ => false,
    }
}

fn entries(list: &[(&str, bool)]) -> Vec<Entry> {
    list.iter()
        .map(|&(id, enabled)| Entry {
            id: id.to_string(),
            enabled,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    #[default]
    System,
    En,
    Es,
    Fr,
    Pt,
    Zh,
    Hi,
    Ar,
    Bn,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Dark,
    Light,
    /// Follow Windows' app mode.
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemeSource {
    /// Material You from the current wallpaper.
    #[default]
    Wallpaper,
    /// Windows' accent colour.
    Accent,
    /// `theme.sourceColor`.
    Custom,
}

/// The screen edge something sits on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GalleryStyle {
    #[default]
    Cinematic,
    Minimal,
    Neon,
}

section!(
    /// Colours.
    ThemeConfig {
        source: SchemeSource = SchemeSource::Wallpaper,
        /// `#rrggbb`, used when `source` is `custom`.
        source_color: String = "#9ccbfb".into(),
        mode: Mode = Mode::Dark,
        /// Material scheme variant: tonalSpot, vibrant, expressive, neutral,
        /// monochrome, fidelity, content, rainbow, fruitSalad.
        variant: String = "tonalSpot".into(),
        /// Liquid glass: the whole shell as clear glass that bends what is
        /// behind it, over the light or the dark mode.
        liquid_glass: bool = false,
        /// How much the glass is coloured, so words on it read: 0 is clear.
        glass_tint: f32 = 0.22,
        /// The glass around the windows: "soft" (it blurs and bends what is
        /// behind), "clear" (only its edge shows) or "pane" (clear, with the
        /// bar and its groups as panes of the menus' glass).
        glass_frame: String = "soft".into(),
        /// How much shows through the glass of the bar and the frame: 1 is
        /// all of it, 0 the theme's solid colour.
        frame_transparency: f32 = 1.0,
    }
);

section!(Transparency {
    enabled: bool = false,
    /// Opacity of the frame and drawers.
    base: f32 = 0.85,
    /// Opacity of the cards inside drawers.
    layers: f32 = 0.4,
});

section!(Scale { scale: f32 = 1.0 });

section!(FontFamily {
    sans: String = "Rubik".into(),
    mono: String = "Cascadia Code".into(),
    material: String = "Material Symbols Rounded".into(),
});

section!(FontConfig {
    family: FontFamily = FontFamily::default(),
    size: Scale = Scale::default(),
});

section!(
    /// Global looks.
    Appearance {
        rounding: Scale = Scale::default(),
        spacing: Scale = Scale::default(),
        padding: Scale = Scale::default(),
        font: FontConfig = FontConfig::default(),
        /// Multiplies every animation duration; 0 turns animations off.
        anim_scale: f32 = 1.0,
        /// Star Play, the arcade start screen, while the shell starts.
        startup_animation: bool = true,
        /// The "Game Over" screens before shutting down, restarting,
        /// signing out or sleeping.
        shutdown_animation: bool = true,
        /// A soft neon light around the windows' area, in the playing
        /// song's cover colour, beating with the music.
        neon_frame: bool = true,
        /// How fast the neon wave travels (1 = the design's rhythm).
        neon_speed: f32 = 1.0,
        /// Thickness multiplier of the neon tube (1 = the design's width).
        neon_width: f32 = 1.0,
        /// How far the neon glow reaches inward (1 = the design's reach).
        neon_height: f32 = 1.0,
        /// How strongly the music expands the neon glow (0 = none).
        neon_expand: f32 = 1.0,
        /// Brightness multiplier of the neon light (1 = the design's).
        neon_intensity: f32 = 1.0,
        /// How hard the shell works for its looks: `max` (performance
        /// first), `balanced` or `visual` (looks first). See
        /// `Appearance::performance`.
        performance: String = "balanced".into(),
        transparency: Transparency = Transparency::default(),
    }
);

section!(General {
    language: Language = Language::System,
    /// Hide the Windows taskbar while the shell runs.
    replace_taskbar: bool = true,
    /// Keep maximized windows inside the frame.
    reserve_space: bool = true,
    /// Look for a newer version while Settings is open, and once a day in
    /// the background (the shell shows a bubble when there is one).
    check_updates: bool = true,
    /// Install updates in the background, once a day.
    auto_update: bool = false,
});

section!(
    /// The frame drawn around every screen.
    Border {
        thickness: f32 = 10.0,
        rounding: f32 = 25.0,
        /// How softly drawers melt into the frame.
        smoothing: f32 = 20.0,
    }
);

section!(Workspaces {
    shown: u32 = 3,
    active_indicator: bool = true,
    show_windows: bool = true,
    max_window_icons: u32 = 10,
    /// With several monitors, each bar shows the apps open on its own (and
    /// the pins); otherwise every bar shows them all.
    per_monitor: bool = true,
});

section!(BarClock {
    show_icon: bool = true,
    show_date: bool = false,
    show_seconds: bool = false,
});

section!(ScrollActions {
    workspaces: bool = true,
    volume: bool = true,
    brightness: bool = true,
});

section!(BarPopouts {
    active_window: bool = true,
    tray: bool = true,
    status_icons: bool = true,
});

/// Which monitors show the bar (`bar.monitors.mode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BarMonitorsMode {
    /// Every connected monitor (the default).
    #[default]
    All,
    /// Only Windows' main monitor.
    Primary,
    /// The monitors listed in `BarMonitors::selected`.
    Selected,
}

section!(
    /// Which monitors show the bar.
    BarMonitors {
        mode: BarMonitorsMode = BarMonitorsMode::All,
        /// Stable monitor ids (device interface paths such as
        /// `\\?\DISPLAY#…`, or `\\.\DISPLAY1` when Windows has none) that
        /// show the bar in `selected` mode.
        selected: Vec<String> = Vec::new(),
    }
);

impl BarMonitors {
    /// Which of `monitors` (stable id, whether it is Windows' primary one)
    /// show the bar, in the same order.
    ///
    /// In `selected` mode, when none of the chosen monitors is connected
    /// (or none was chosen), the primary one shows the bar so it never
    /// disappears; likewise `primary` mode falls back to the first monitor
    /// if Windows reports no primary flag.
    #[must_use]
    pub fn visible(&self, monitors: &[(&str, bool)]) -> Vec<bool> {
        let primary = || {
            let mut shown = vec![false; monitors.len()];
            if let Some(at) = monitors
                .iter()
                .position(|&(_, is_primary)| is_primary)
                .or_else(|| (!monitors.is_empty()).then_some(0))
            {
                shown[at] = true;
            }
            shown
        };
        match self.mode {
            BarMonitorsMode::All => vec![true; monitors.len()],
            BarMonitorsMode::Primary => primary(),
            BarMonitorsMode::Selected => {
                // Device paths are case-insensitive in Windows.
                let shown: Vec<bool> = monitors
                    .iter()
                    .map(|&(id, _)| {
                        self.selected
                            .iter()
                            .any(|chosen| chosen.eq_ignore_ascii_case(id))
                    })
                    .collect();
                if shown.iter().any(|&on| on) {
                    shown
                } else {
                    primary()
                }
            }
        }
    }

    /// Whether `monitors` (stable id, primary flag) show the bar on the
    /// monitor at `index`.
    #[must_use]
    pub fn shown_at(&self, monitors: &[(&str, bool)], index: usize) -> bool {
        self.visible(monitors).get(index).copied().unwrap_or(false)
    }
}

section!(
    /// The bar along one screen edge.
    Bar {
        /// The edge it sits on: left (the default), right, top or bottom.
        side: Side = Side::Left,
        /// Its items gathered in the middle on a soft glass island (as a
        /// dock) instead of spread along the edge.
        centered: bool = false,
        /// Always shown and reserved; otherwise it slides out on hover.
        persistent: bool = true,
        /// Which monitors show the bar: all (the default), only the main
        /// one, or the chosen ones.
        monitors: BarMonitors = BarMonitors::default(),
        /// What the bar's active-window item reads when no window is open
        /// (the bare desktop). Blank falls back to "Norbanner".
        default_title: String = DEFAULT_BAR_TITLE.into(),
        /// An image file for the logo at the top (PNG with transparency
        /// works best); empty uses Norbanner's.
        logo: String = String::new(),
        show_on_hover: bool = true,
        drag_threshold: f32 = 20.0,
        entries: Vec<Entry> = entries(&[
            ("logo", true),
            ("workspaces", true),
            ("spacer", true),
            ("activeWindow", true),
            ("spacer", true),
            // The song playing: its cover, title, play/pause and progress.
            ("music", true),
            ("tray", true),
            // Off until switched on: it looks the weather up by the
            // machine's address.
            ("weather", false),
            ("clock", true),
            ("statusIcons", true),
            // The user's picture: the control centre comes out of it.
            ("power", true),
        ]),
        status_icons: Vec<Entry> = entries(&[
            // Only the battery: the rest is in the control centre.
            ("lockStatus", false),
            ("audio", false),
            ("microphone", false),
            // Only shows with two or more keyboard layouts installed.
            ("kbLayout", true),
            ("network", false),
            ("bluetooth", false),
            ("battery", true),
        ]),
        workspaces: Workspaces = Workspaces::default(),
        clock: BarClock = BarClock::default(),
        scroll_actions: ScrollActions = ScrollActions::default(),
        popouts: BarPopouts = BarPopouts::default(),
        /// Apps pinned to the bar, in order (`shell:AppsFolder\…` ids or
        /// program paths). Unset, the bar shows Windows' taskbar pins; the
        /// first pin or unpin in the bar starts this list from them.
        #[serde(skip_serializing_if = "Option::is_none")]
        pins: Option<Vec<String>> = None,
        /// The user's app folders beside the pins (Games, Office…), each
        /// opening as a bubble of its apps.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        folders: Vec<BarFolder> = Vec::new(),
    }
);

/// An app folder in the bar: a name the user gave it and its apps' ids.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarFolder {
    pub name: String,
    pub apps: Vec<String>,
}

section!(
    /// The drawer at the top: date, calendar, media, resources.
    Dashboard {
        enabled: bool = true,
        /// Ordered dashboard tabs. `terminal` is available but hidden by default.
        sections: Vec<String> = vec!["dashboard".into(), "media".into(), "performance".into(), "weather".into(), "workspaces".into()],
        show_on_hover: bool = true,
        drag_threshold: f32 = 50.0,
        /// The edge it opens from: top (the default), bottom, left or right.
        side: Side = Side::Top,
        /// Refresh interval of the resource meters, in milliseconds.
        resource_update_interval: u32 = 1000,
        /// A small island at the top shows the playing song's synced lyrics.
        /// Off by default: it looks the song up on lrclib.net and on
        /// Better Lyrics (Unison and its API).
        lyrics: bool = false,
        /// How the lyrics move: `sweep` (colour fills word by word), `word`
        /// (the word being sung stands out), `line` (whole lines slide in)
        /// or `fade` (lines fade into each other).
        lyrics_animation: String = "sweep".into(),
        /// How the playing song looks: `front` (the cover fills the card,
        /// the title over it) or `classic` (a round cover in a progress arc).
        media_style: String = "front".into(),
        /// Performance page arrangement: `rings`, `tiles` or `caelestia`.
        performance_style: String = "rings".into(),
        /// Size of the dashboard, 1 = normal.
        scale: f32 = 1.0,
    }
);

section!(
    /// The app launcher at the bottom.
    Launcher {
        enabled: bool = true,
        show_on_hover: bool = false,
        drag_threshold: f32 = 50.0,
        /// The edge it opens from: bottom (the default), top, left or right.
        side: Side = Side::Bottom,
        action_prefix: String = ">".into(),
        /// `super` (tap the Windows key), `alt+space`, `ctrl+space`, or `none`.
        hotkey: String = "super".into(),
        /// Shortcuts that run a launcher command from anywhere: the
        /// command's id (`wallpaper`, `neon`…) and its keys
        /// (`ctrl+shift+w`).
        shortcuts: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new(),
        enable_calculator: bool = true,
        /// Wallpaper gallery selection style.
        gallery_style: GalleryStyle = GalleryStyle::Cinematic,
        /// Enables the gallery's selection animation and motion effects.
        gallery_animation: bool = true,
        /// Whether Settings has been opened: until then its button in the
        /// launcher glows, so it is found.
        settings_seen: bool = false,
    }
);

section!(
    /// Volume and brightness sliders on the right edge (the left one when
    /// the bar is on the right).
    Osd {
        enabled: bool = true,
        hide_delay: u32 = 2000,
        enable_brightness: bool = true,
        enable_microphone: bool = false,
        /// Each app's volume beside the main one, as Windows' mixer.
        enable_mixer: bool = true,
        /// Clicking the bar's volume icon opens the volume mixer instead of
        /// muting. While the mixer is enabled this also turns the audio
        /// status icon on in the bar.
        volume_icon_opens_mixer: bool = false,
        /// Where along the edge they come out, and so where resting the
        /// pointer opens them: `top`, `center` or `bottom`.
        position: String = "center".into(),
    }
);

section!(
    /// The control centre beside the user's picture: Wi-Fi, music, sliders,
    /// tiles, the timer and the session buttons.
    Session {
        enabled: bool = true,
        drag_threshold: f32 = 30.0,
        /// `ctrl+alt+delete`-free shortcut for the session menu.
        hotkey: String = "ctrl+alt+end".into(),
        /// Ask for confirmation in Norbanner's own UI before shutting down or
        /// restarting (not for lock, sleep, hibernate or sign out).
        confirm_power: bool = true,
    }
);

section!(Services {
    use_twelve_hour_clock: bool = false,
    /// Maximum volume the sliders reach, 1 = 100 %.
    max_volume: f32 = 1.0,
    audio_increment: f32 = 0.05,
    brightness_increment: f32 = 0.1,
    weather_location: String = String::new(),
    use_fahrenheit: bool = false,
});

section!(Paths {
    /// Folder the wallpaper switcher lists; empty means Pictures\Wallpapers.
    wallpaper_dir: String = String::new(),
});

section!(
    /// One widget on the desktop.
    Widget {
        /// `clock`, `music`, `lyrics`, `calendar`, `notes`, `system` or
        /// `claude` (Claude Code's tokens).
        kind: String = "clock".into(),
        /// How it looks; each kind has its own (see `WIDGET_STYLES`).
        style: String = String::new(),
        /// Theme colour it is drawn in: `primary`, `secondary` or `tertiary`.
        color: String = "primary".into(),
        /// Card behind it: `glass` (frosted wallpaper), `solid` or `none`.
        background: String = "glass".into(),
        /// Which screen: 0 is the main one, then the others left to right.
        screen: u32 = 0,
        /// Top-left corner as a fraction of the screen (0–1), so widgets keep
        /// their place when the resolution changes.
        x: f32 = 0.1,
        y: f32 = 0.1,
        /// Size in logical pixels.
        width: f32 = 300.0,
        height: f32 = 160.0,
        /// The text of a `notes` widget.
        text: String = String::new(),
        /// Which kept note a `notes` widget shows (the shell keeps every
        /// note apart from the widgets, in `notes\notes.json`); 0 = none yet.
        note: u64 = 0,
        /// The pieces it shows (see `WIDGET_PARTS`); empty shows its defaults.
        parts: Vec<String> = Vec::new(),
        /// The font of its main text (a clock's time): empty is the
        /// theme's; otherwise one of `WIDGET_FONTS`.
        font: String = String::new(),
        /// Turned in depth, in degrees: positive brings its left side
        /// closer and sends the right side back; 0 is flat.
        tilt: f32 = 0.0,
        /// Turned in depth around the horizontal axis, in degrees: positive
        /// brings its top closer and sends the bottom back. Combines with
        /// `tilt`.
        tilt_y: f32 = 0.0,
        /// How fast a `drip` music widget drips:
        /// `slow`, `normal` or `fast`.
        drip: String = "normal".into(),
        /// A clock behind what stands out in the wallpaper.
        depth: bool = false,
        /// A clock's date apart from it, to be moved on its own.
        date_free: bool = false,
        /// Where that date is (top-left corner, as a fraction of the
        /// screen); below 0, under the clock.
        date_x: f32 = -1.0,
        date_y: f32 = -1.0,
        /// The size of its letters, in logical pixels.
        date_size: f32 = 22.0,
    }
);

/// How hard the shell works for its looks (`appearance.performance`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Performance {
    /// Fewer frames, shorter animations, no glass blur and no neon frame.
    Max,
    Balanced,
    /// Every effect, at the smoothest rate.
    Visual,
}

impl Appearance {
    #[must_use]
    pub fn performance(&self) -> Performance {
        match self.performance.as_str() {
            "max" => Performance::Max,
            "visual" => Performance::Visual,
            _ => Performance::Balanced,
        }
    }

    /// The animation durations' multiplier, the profile's included: the
    /// performance profile shortens them.
    #[must_use]
    pub fn anim(&self) -> f32 {
        match self.performance() {
            Performance::Max => self.anim_scale * 0.6,
            _ => self.anim_scale,
        }
    }

    /// Milliseconds between frames of the desktop's moving widgets;
    /// `smooth` for the ones that move every frame (Beautiful lyrics).
    #[must_use]
    pub fn frame_ms(&self, smooth: bool) -> u32 {
        match (self.performance(), smooth) {
            (Performance::Max, true) => 33,
            (Performance::Max, false) => 50,
            (Performance::Balanced, true) | (Performance::Visual, _) => 16,
            (Performance::Balanced, false) => 33,
        }
    }

    /// Whether the neon frame shows (on, and not in the performance
    /// profile).
    #[must_use]
    pub fn neon(&self) -> bool {
        self.neon_frame && self.performance() != Performance::Max
    }

    /// Whether panels are frosted glass (the blurred wallpaper under them);
    /// the performance profile draws them plain.
    #[must_use]
    pub fn glass(&self) -> bool {
        self.performance() != Performance::Max
    }
}

/// Fonts a widget's main text can use besides the theme's (Windows ships
/// them all).
pub const WIDGET_FONTS: &[&str] = &[
    "Bahnschrift",
    "Segoe UI Variable Display",
    "Cascadia Code",
    "Georgia",
    "Impact",
    "Consolas",
    "Segoe Print",
    "Gabriola",
    "Ink Free",
    // Ships with Norbanner (see `assets/fonts/FaithCollapsing-READ-ME.txt`).
    "Faith Collapsing",
];

/// Styles each widget kind offers, the first being its default.
pub const WIDGET_STYLES: &[(&str, &[&str])] = &[
    (
        "clock",
        &[
            "digital", "analog", "stacked", "flip", "neon", "words", "rings", "dots", "orbit",
            "gradient", "lcd", "outline", "huge", "liquid",
        ],
    ),
    (
        "music",
        &[
            "crystal", "wave", "vinyl", "poster", "pill", "spectrum", "record", "front", "drip",
        ],
    ),
    ("claude", &["summary", "chart"]),
    (
        "lyrics",
        &[
            "beautiful",
            "karaoke",
            "pop",
            "wave",
            "neon",
            "typewriter",
            "lines",
        ],
    ),
    ("calendar", &["month"]),
    ("notes", &["paper", "list", "sticky", "terminal"]),
    ("system", &["rings", "bars"]),
    (
        "visualizer",
        &["bars", "wave", "circle", "fluid", "minimal", "pulse"],
    ),
];

/// Pieces each widget kind can show or hide, and whether each shows by
/// default.
pub const WIDGET_PARTS: &[(&str, &[(&str, bool)])] = &[
    ("clock", &[("date", true), ("seconds", false)]),
    (
        "music",
        &[
            ("cover", true),
            ("title", true),
            ("artist", true),
            ("progress", true),
            ("time", true),
            ("controls", true),
        ],
    ),
    ("lyrics", &[("title", true)]),
];

impl Widget {
    /// Whether it goes behind the wallpaper's subject.
    #[must_use]
    pub fn in_depth(&self) -> bool {
        self.depth && self.kind == "clock"
    }

    /// Whether its date goes on its own.
    #[must_use]
    pub fn free_date(&self) -> bool {
        self.date_free && self.kind == "clock" && self.shows("date")
    }

    /// Whether it shows `part` (its own choice, or the kind's default).
    #[must_use]
    pub fn shows(&self, part: &str) -> bool {
        if self.parts.is_empty() {
            WIDGET_PARTS
                .iter()
                .find(|(kind, _)| *kind == self.kind)
                .and_then(|(_, parts)| parts.iter().find(|(p, _)| *p == part))
                .is_some_and(|(_, on)| *on)
        } else {
            self.parts.iter().any(|p| p == part)
        }
    }

    /// Shows or hides `part`, starting from the defaults.
    pub fn set_part(&mut self, part: &str, on: bool) {
        if self.parts.is_empty() {
            self.parts = WIDGET_PARTS
                .iter()
                .find(|(kind, _)| *kind == self.kind)
                .map(|(_, parts)| {
                    parts
                        .iter()
                        .filter(|(_, on)| *on)
                        .map(|(p, _)| (*p).to_string())
                        .collect()
                })
                .unwrap_or_default();
        }
        self.parts.retain(|p| p != part);
        if on {
            self.parts.push(part.to_string());
        }
        // Nothing left: a marker keeps "all hidden" from meaning defaults.
        if self.parts.is_empty() {
            self.parts.push("none".into());
        }
    }
}

/// Smallest size of each widget kind, in logical pixels.
#[must_use]
pub fn widget_min_size(kind: &str, style: &str) -> (f32, f32) {
    // Each style needs its own room: below it, its parts would overlap.
    match (kind, style) {
        ("clock", "analog") => (170.0, 170.0),
        ("clock", "stacked") => (160.0, 210.0),
        ("clock", "flip") => (250.0, 120.0),
        ("clock", "words") => (230.0, 220.0),
        ("clock", "rings") => (240.0, 140.0),
        ("clock", "orbit") => (180.0, 180.0),
        ("clock", "dots") => (250.0, 110.0),
        ("clock", _) => (230.0, 120.0),
        ("music", "wave") => (360.0, 160.0),
        ("music", "vinyl") => (400.0, 170.0),
        ("music", "poster") => (230.0, 320.0),
        ("music", "pill") => (280.0, 76.0),
        ("music", "spectrum") => (360.0, 150.0),
        ("music", "record") => (400.0, 170.0),
        ("music", "front") => (220.0, 320.0),
        ("music", "drip") => (240.0, 380.0),
        ("music", _) => (330.0, 150.0),
        ("lyrics", "lines") => (300.0, 140.0),
        ("lyrics", "beautiful") => (320.0, 200.0),
        ("lyrics", _) => (280.0, 100.0),
        ("calendar", _) => (240.0, 240.0),
        ("notes", "sticky") => (180.0, 180.0),
        ("notes", "terminal") => (220.0, 140.0),
        ("notes", _) => (190.0, 150.0),
        ("system", "bars") => (250.0, 160.0),
        ("system", _) => (270.0, 130.0),
        ("claude", "chart") => (270.0, 200.0),
        ("claude", _) => (270.0, 160.0),
        ("visualizer", "circle" | "pulse") => (150.0, 150.0),
        ("visualizer", _) => (160.0, 70.0),
        _ => (120.0, 80.0),
    }
}

/// The size each style is designed at, in logical pixels: a widget takes it
/// when added or when its style changes (the user may resize it after).
#[must_use]
pub fn widget_size(kind: &str, style: &str) -> (f32, f32) {
    match (kind, style) {
        ("clock", "analog") => (240.0, 240.0),
        ("clock", "stacked") => (220.0, 300.0),
        ("clock", "flip") => (380.0, 180.0),
        ("clock", "neon") => (360.0, 170.0),
        ("clock", "words") => (300.0, 290.0),
        ("clock", "rings") => (340.0, 200.0),
        ("clock", "dots") => (380.0, 160.0),
        ("clock", "orbit") => (260.0, 260.0),
        ("clock", "gradient") => (380.0, 190.0),
        ("clock", "lcd") => (340.0, 150.0),
        ("clock", "outline") => (380.0, 190.0),
        ("clock", "huge") => (680.0, 300.0),
        ("clock", "liquid") => (460.0, 220.0),
        ("clock", _) => (340.0, 160.0),
        ("music", "wave") => (420.0, 180.0),
        ("music", "vinyl") => (480.0, 200.0),
        ("music", "poster") => (260.0, 380.0),
        ("music", "pill") => (360.0, 84.0),
        ("music", "spectrum") => (420.0, 170.0),
        ("music", "record") => (480.0, 200.0),
        ("music", "front") => (260.0, 380.0),
        ("music", "drip") => (300.0, 540.0),
        ("music", _) => (380.0, 180.0),
        ("lyrics", "lines") => (480.0, 180.0),
        ("lyrics", "beautiful") => (520.0, 320.0),
        ("lyrics", _) => (480.0, 130.0),
        ("calendar", _) => (280.0, 280.0),
        ("notes", "sticky") => (240.0, 240.0),
        ("notes", "terminal") => (320.0, 200.0),
        ("notes", _) => (260.0, 220.0),
        ("system", "bars") => (300.0, 180.0),
        ("system", _) => (330.0, 150.0),
        ("claude", "chart") => (330.0, 230.0),
        ("claude", _) => (330.0, 180.0),
        ("visualizer", "circle" | "pulse") => (240.0, 240.0),
        ("visualizer", "minimal") => (220.0, 100.0),
        ("visualizer", _) => (380.0, 160.0),
        _ => (240.0, 160.0),
    }
}

fn widget(kind: &str, x: f32, y: f32, width: f32, height: f32) -> Widget {
    Widget {
        kind: kind.into(),
        x,
        y,
        width,
        height,
        ..Widget::default()
    }
}

section!(
    /// A category box on the desktop, as the user left it.
    FenceSetting {
        /// Top-left corner as a fraction of the screen; below 0 the shell
        /// places it.
        x: f32 = -1.0,
        y: f32 = -1.0,
        /// Columns of icons; 0 picks them from how many there are.
        columns: u32 = 0,
        /// Only the title shows.
        collapsed: bool = false,
        /// Kept where it is: no dragging.
        locked: bool = false,
        /// Rows of icons shown before it scrolls; 0 fits the content.
        rows: u32 = 0,
        /// What its surface looks like: `glass`, `liquid`, `solid` or `none`.
        background: String = "glass".into(),
        /// Rolls up to its title unless the pointer is over it.
        auto_hide: bool = false,
    }
);

section!(
    /// A saved arrangement of the desktop, applied from Settings.
    DesktopTheme {
        name: String = String::new(),
        widgets: Vec<Widget> = Vec::new(),
        arrange: String = "free".into(),
        hover_effect: String = "lift".into(),
    }
);

section!(
    /// Norbanner's own desktop: widgets over the wallpaper, behind windows.
    Desktop {
        /// Norbanner's own desktop in place of Windows': the wallpaper, the
        /// Desktop folder's icons and widgets.
        enabled: bool = true,
        /// Draw the wallpaper behind the desktop. Off, the real one shows
        /// through (Wallpaper Engine's included).
        wallpaper: bool = true,
        /// Take the colours and the glass from the screen itself, so they
        /// match what a wallpaper program draws; off, from the wallpaper
        /// file (cheaper, but only as faithful as its preview).
        sample_screen: bool = true,
        /// Show the Desktop folder's files and shortcuts.
        icons: bool = true,
        /// Desktop icon size preset: `small`, `medium`, `large` or `custom`.
        icon_size: String = "medium".into(),
        /// Custom desktop icon size, in logical pixels (16–64).
        custom_icon_size: u32 = 46,
        /// What an icon does under the pointer: `lift`, `glow`, `tile` or
        /// `none`.
        hover_effect: String = "lift".into(),
        /// Folders drawn in the theme's colours instead of Windows' yellow.
        themed_folders: bool = true,
        /// Those folders as panes of glass: the wallpaper, blurred, shows
        /// through them.
        glass_folders: bool = true,
        /// Where each desktop item sits: its id (path, lowercase) and its
        /// cell (column, row). Unknown items fill the first free cells; at
        /// first the layout comes from Windows' desktop.
        icon_cells: std::collections::BTreeMap<String, [u32; 2]> = std::collections::BTreeMap::new(),
        /// How icons are laid out: `free` (where the user puts them) or
        /// `categories` (grouped in a box per category, placed by the shell).
        arrange: String = "free".into(),
        /// Categories the user gave items (id, lowercase → category key),
        /// over the ones guessed from their names.
        icon_categories: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new(),
        /// Each category box's place, columns and state, by category key.
        fences: std::collections::BTreeMap<String, FenceSetting> = std::collections::BTreeMap::new(),
        /// An animated wallpaper behind the icons and widgets: a GIF or a
        /// video file. Empty: Windows' wallpaper shows. Wallpaper Engine,
        /// while it runs, always comes first.
        #[serde(skip_serializing_if = "String::is_empty")]
        live_wallpaper: String = String::new(),
        /// Arrangements the user saved as themes.
        themes: Vec<DesktopTheme> = Vec::new(),
        /// The widgets of each arrangement of screens (keyed by their sizes,
        /// main screen first: `1536x864+1920x1080`), so the laptop alone
        /// and the laptop with a monitor each keep their own desk.
        layouts: std::collections::BTreeMap<String, Vec<Widget>> = std::collections::BTreeMap::new(),
        /// The arrangement `widgets` belongs to.
        layout_key: String = String::new(),
        widgets: Vec<Widget> = vec![
            widget("clock", 0.05, 0.08, 330.0, 170.0),
            widget("music", 0.05, 0.3, 360.0, 150.0),
        ],
    }
);

impl Desktop {
    /// The desktop icon image size selected by the user, in logical pixels.
    #[must_use]
    pub fn icon_size_px(&self) -> u32 {
        match self.icon_size.as_str() {
            "small" => 32,
            "large" => 64,
            "custom" => self.custom_icon_size,
            _ => 46,
        }
    }
}

section!(
    /// The whole configuration.
    Config {
        version: u32 = CURRENT_VERSION,
        appearance: Appearance = Appearance::default(),
        theme: ThemeConfig = ThemeConfig::default(),
        general: General = General::default(),
        border: Border = Border::default(),
        bar: Bar = Bar::default(),
        dashboard: Dashboard = Dashboard::default(),
        launcher: Launcher = Launcher::default(),
        osd: Osd = Osd::default(),
        session: Session = Session::default(),
        services: Services = Services::default(),
        paths: Paths = Paths::default(),
        desktop: Desktop = Desktop::default(),
    }
);

impl Config {
    /// Whether the bar shows the keyboard language, and so the shell (not
    /// Windows) answers Win+Space.
    #[must_use]
    pub fn keyboard_switcher(&self) -> bool {
        self.bar
            .status_icons
            .iter()
            .any(|e| e.id == "kbLayout" && e.enabled)
    }

    /// Clamps values the shell cannot draw sensibly.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        let b = &mut self.border;
        b.thickness = b.thickness.clamp(2.0, 60.0);
        b.rounding = b.rounding.clamp(0.0, 80.0);
        b.smoothing = b.smoothing.clamp(0.0, 80.0);
        let a = &mut self.appearance;
        a.anim_scale = a.anim_scale.clamp(0.0, 5.0);
        a.neon_speed = a.neon_speed.clamp(0.25, 4.0);
        a.neon_width = a.neon_width.clamp(0.25, 4.0);
        a.neon_height = a.neon_height.clamp(0.25, 4.0);
        a.neon_expand = a.neon_expand.clamp(0.0, 3.0);
        a.neon_intensity = a.neon_intensity.clamp(0.2, 2.0);
        for scale in [
            &mut a.rounding,
            &mut a.spacing,
            &mut a.padding,
            &mut a.font.size,
        ] {
            scale.scale = scale.scale.clamp(0.25, 4.0);
        }
        a.transparency.base = a.transparency.base.clamp(0.0, 1.0);
        a.transparency.layers = a.transparency.layers.clamp(0.0, 1.0);
        self.bar.workspaces.shown = self.bar.workspaces.shown.clamp(1, 20);
        // The desktop title is trimmed; left blank, it goes back to Norbanner.
        let title = self.bar.default_title.trim().to_string();
        self.bar.default_title = if title.is_empty() {
            DEFAULT_BAR_TITLE.to_string()
        } else {
            title
        };
        // Chosen monitors: trimmed, without blanks or repeats.
        let mut seen = std::collections::BTreeSet::new();
        self.bar.monitors.selected = std::mem::take(&mut self.bar.monitors.selected)
            .into_iter()
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty() && seen.insert(id.clone()))
            .collect();
        // Lists saved before an item existed lack it: it joins, switched off,
        // before the clock (or last), so Settings offers it.
        if !self.bar.entries.iter().any(|e| e.id == "weather") {
            let at = self
                .bar
                .entries
                .iter()
                .position(|e| e.id == "clock")
                .unwrap_or(self.bar.entries.len());
            self.bar.entries.insert(
                at,
                Entry {
                    id: "weather".to_string(),
                    enabled: false,
                },
            );
        }
        // The bar's music item, new: before the tray (or the weather, or
        // the clock), on, since it only shows while something plays.
        if !self.bar.entries.iter().any(|e| e.id == "music") {
            let at = ["tray", "weather", "clock"]
                .iter()
                .find_map(|id| self.bar.entries.iter().position(|e| e.id == *id))
                .unwrap_or(self.bar.entries.len());
            self.bar.entries.insert(
                at,
                Entry {
                    id: "music".to_string(),
                    enabled: true,
                },
            );
        }
        // Version 3: the language indicator became the keyboard switcher,
        // on by default; before, it did nothing and was off.
        if self.version < 3 {
            match self
                .bar
                .status_icons
                .iter_mut()
                .find(|e| e.id == "kbLayout")
            {
                Some(entry) => entry.enabled = true,
                None => self.bar.status_icons.insert(
                    0,
                    Entry {
                        id: "kbLayout".to_string(),
                        enabled: true,
                    },
                ),
            }
        }
        if self.launcher.action_prefix.trim().is_empty() {
            self.launcher.action_prefix = ">".into();
        }
        // Settings clears a shortcut by leaving it empty.
        self.launcher.shortcuts = std::mem::take(&mut self.launcher.shortcuts)
            .into_iter()
            .map(|(id, keys)| (id.trim().to_lowercase(), keys.trim().to_lowercase()))
            .filter(|(id, keys)| !id.is_empty() && !keys.is_empty())
            .collect();
        // Version 4: the control centre, beside the user's picture, took over
        // what the status icons did: only the battery stays in the bar (and
        // the keyboard's language, which is more than an icon).
        if self.version < 4 && self.session.enabled {
            for entry in &mut self.bar.status_icons {
                if !matches!(entry.id.as_str(), "battery" | "kbLayout") {
                    entry.enabled = false;
                }
            }
            match self.bar.entries.iter_mut().find(|e| e.id == "power") {
                Some(entry) => entry.enabled = true,
                None => self.bar.entries.push(Entry {
                    id: "power".to_string(),
                    enabled: true,
                }),
            }
        }
        // Opening the mixer from the bar's volume icon needs that icon on the
        // bar (and the status icons item showing) for the click to reach it.
        // Without the mixer nothing is forced.
        if self.osd.volume_icon_opens_mixer && self.osd.enable_mixer {
            match self.bar.status_icons.iter_mut().find(|e| e.id == "audio") {
                Some(entry) => entry.enabled = true,
                None => {
                    let at = self
                        .bar
                        .status_icons
                        .iter()
                        .position(|e| e.id == "lockStatus")
                        .map_or(0, |i| i + 1);
                    self.bar.status_icons.insert(
                        at,
                        Entry {
                            id: "audio".to_string(),
                            enabled: true,
                        },
                    );
                }
            }
            match self.bar.entries.iter_mut().find(|e| e.id == "statusIcons") {
                Some(entry) => entry.enabled = true,
                None => {
                    let at = ["clock", "power"]
                        .iter()
                        .find_map(|id| self.bar.entries.iter().position(|e| e.id == *id))
                        .unwrap_or(self.bar.entries.len());
                    self.bar.entries.insert(
                        at,
                        Entry {
                            id: "statusIcons".to_string(),
                            enabled: true,
                        },
                    );
                }
            }
        }
        // 0.1.96 had depth as a style of its own, always without a card and
        // white unless given a colour.
        let desktop = &mut self.desktop;
        for w in desktop
            .widgets
            .iter_mut()
            .chain(desktop.layouts.values_mut().flatten())
            .chain(desktop.themes.iter_mut().flat_map(|t| &mut t.widgets))
        {
            w.date_size = w.date_size.clamp(10.0, 160.0);
            if w.kind == "clock" && w.style == "depth" {
                w.style = "huge".into();
                w.depth = true;
                w.background = "none".into();
                if parse_hex(&w.color).is_none() {
                    w.color = "#ffffff".into();
                }
            }
        }
        self.dashboard.scale = self.dashboard.scale.clamp(0.7, 1.5);
        if !matches!(
            self.dashboard.lyrics_animation.as_str(),
            "beautiful" | "sweep" | "word" | "line" | "fade"
        ) {
            self.dashboard.lyrics_animation = "sweep".into();
        }
        if !matches!(self.osd.position.as_str(), "top" | "center" | "bottom") {
            self.osd.position = "center".into();
        }
        if !matches!(self.dashboard.media_style.as_str(), "front" | "classic") {
            self.dashboard.media_style = "front".into();
        }
        if !matches!(
            self.desktop.hover_effect.as_str(),
            "lift" | "glow" | "tile" | "none"
        ) {
            self.desktop.hover_effect = "lift".into();
        }
        if !matches!(
            self.desktop.icon_size.as_str(),
            "small" | "medium" | "large" | "custom"
        ) {
            self.desktop.icon_size = "medium".into();
        }
        self.desktop.custom_icon_size = self.desktop.custom_icon_size.clamp(16, 64);
        if !matches!(self.desktop.arrange.as_str(), "free" | "categories") {
            self.desktop.arrange = "free".into();
        }
        for w in &mut self.desktop.widgets {
            let styles = WIDGET_STYLES
                .iter()
                .find(|(kind, _)| *kind == w.kind)
                .map_or(&[][..], |(_, styles)| *styles);
            if !styles.contains(&w.style.as_str()) {
                w.style = styles.first().copied().unwrap_or_default().into();
            }
            if !matches!(w.color.as_str(), "primary" | "secondary" | "tertiary")
                && parse_hex(&w.color).is_none()
            {
                w.color = "primary".into();
            }
            if !matches!(w.background.as_str(), "glass" | "liquid" | "solid" | "none") {
                w.background = "glass".into();
            }
            let (min_w, min_h) = widget_min_size(&w.kind, &w.style);
            w.width = w.width.clamp(min_w, 2000.0);
            w.height = w.height.clamp(min_h, 2000.0);
            w.x = w.x.clamp(0.0, 0.98);
            w.y = w.y.clamp(0.0, 0.98);
            w.tilt = w.tilt.clamp(-35.0, 35.0);
        }
        let s = &mut self.services;
        s.max_volume = s.max_volume.clamp(0.1, 1.0);
        s.audio_increment = s.audio_increment.clamp(0.01, 0.5);
        s.brightness_increment = s.brightness_increment.clamp(0.01, 0.5);
        self.version = CURRENT_VERSION;
        self
    }
}

/// `%APPDATA%\Norbanner\shell.json`, or `NORBANNER_CONFIG` when set (handy for
/// trying settings without touching the real file).
#[must_use]
pub fn default_path() -> PathBuf {
    env::var_os("NORBANNER_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir().join("shell.json"))
}

/// `%APPDATA%\Norbanner`.
#[must_use]
pub fn data_dir() -> PathBuf {
    PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("Norbanner")
}

/// Reads the configuration; `None` when the file does not exist yet.
pub fn load(path: &Path) -> Result<Option<Config>, ConfigError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(ConfigError::Io {
                path: path.to_owned(),
                source,
            });
        }
    };
    // Tolerate a byte-order mark left by editors such as Notepad.
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text)
        .map(|config: Config| Some(config.sanitized()))
        .map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source,
        })
}

/// Reads the configuration, falling back to defaults when it is missing or
/// broken (a broken file is reported, never overwritten).
#[must_use]
pub fn load_or_default(path: &Path) -> (Config, Option<ConfigError>) {
    match load(path) {
        Ok(config) => (config.unwrap_or_default(), None),
        Err(error) => (Config::default(), Some(error)),
    }
}

pub fn save(path: &Path, config: &Config) -> Result<(), ConfigError> {
    let _lock = lock_for_write(path)?;
    write_config(path, config)
}

/// Reads, edits and writes the configuration under a lock, so Settings and
/// the shell never overwrite each other's changes.
pub fn update(path: &Path, edit: impl FnOnce(Config) -> Config) -> Result<Config, ConfigError> {
    let _lock = lock_for_write(path)?;
    let config = edit(load(path)?.unwrap_or_default()).sanitized();
    write_config(path, &config)?;
    Ok(config)
}

/// Merges a JSON patch (as Settings sends it) into the saved configuration.
/// Objects merge recursively; any other value replaces the saved one.
pub fn patch(path: &Path, patch: serde_json::Value) -> Result<Config, ConfigError> {
    let _lock = lock_for_write(path)?;
    let saved = load(path)?.unwrap_or_default();
    let mut value = serde_json::to_value(saved)?;
    merge(&mut value, patch);
    let config: Config = serde_json::from_value(value).map_err(|source| ConfigError::Parse {
        path: path.to_owned(),
        source,
    })?;
    let config = config.sanitized();
    write_config(path, &config)?;
    Ok(config)
}

fn merge(into: &mut serde_json::Value, from: serde_json::Value) {
    match (into, from) {
        (serde_json::Value::Object(into), serde_json::Value::Object(from)) => {
            for (key, value) in from {
                merge(into.entry(key).or_insert(serde_json::Value::Null), value);
            }
        }
        (into, from) => *into = from,
    }
}

fn lock_for_write(path: &Path) -> Result<File, ConfigError> {
    let io_error = |source| ConfigError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(io_error)?;
    }
    // Lock a separate file so the atomic rename cannot replace the lock.
    // Closing the handle releases it, including when a process exits.
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("json.lock"))
        .map_err(io_error)?;
    let start = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_millis(200) => {
                thread::sleep(Duration::from_millis(4));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(io_error(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "another Norbanner process is saving the configuration",
                )));
            }
            Err(TryLockError::Error(error)) => return Err(io_error(error)),
        }
    }
}

fn write_config(path: &Path, config: &Config) -> Result<(), ConfigError> {
    let io_error = |source| ConfigError::Io {
        path: path.to_owned(),
        source,
    };
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_string_pretty(config)?).map_err(io_error)?;
    fs::rename(&temporary, path).map_err(io_error)
}

/// Parses `#rrggbb` / `rrggbb`.
#[must_use]
pub fn parse_hex(text: &str) -> Option<u32> {
    let hex = text.trim().trim_start_matches('#');
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    #[test]
    fn shortcuts_are_tidied_and_empty_ones_dropped() {
        let mut config = Config::default();
        for (id, keys) in [(" Wallpaper", "Ctrl+Shift+W "), ("next", ""), ("", "f8")] {
            config.launcher.shortcuts.insert(id.into(), keys.into());
        }
        let shortcuts = config.sanitized().launcher.shortcuts;
        assert_eq!(shortcuts.len(), 1);
        assert_eq!(shortcuts["wallpaper"], "ctrl+shift+w");
    }

    #[test]
    fn apps_and_name_swap_both_ways() {
        let mut entries = super::Bar::default().entries;
        let ids = |e: &[super::Entry]| e.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        let before = ids(&entries);
        assert!(super::swap_apps_and_name(&mut entries));
        let after = ids(&entries);
        let at = |v: &[String], id: &str| v.iter().position(|x| x == id);
        assert_eq!(at(&after, "activeWindow"), at(&before, "workspaces"));
        assert_eq!(at(&after, "workspaces"), at(&before, "activeWindow"));
        assert!(super::swap_apps_and_name(&mut entries));
        assert_eq!(ids(&entries), before);
        let mut none: Vec<super::Entry> = Vec::new();
        assert!(!super::swap_apps_and_name(&mut none));
    }

    use super::*;

    #[test]
    fn the_depth_style_becomes_the_switch() -> Result<(), serde_json::Error> {
        let config: Config = serde_json::from_str(
            r#"{"desktop":{"widgets":[{"kind":"clock","style":"depth","width":500}],
                "layouts":{"1x1":[{"kind":"clock","style":"depth"}]}}}"#,
        )?;
        let config = config.sanitized();
        for w in [
            &config.desktop.widgets[0],
            &config.desktop.layouts["1x1"][0],
        ] {
            assert!(w.in_depth());
            assert_eq!((w.style.as_str(), w.background.as_str()), ("huge", "none"));
        }
        assert_eq!(config.desktop.widgets[0].width, 500.0);
        Ok(())
    }

    #[test]
    fn every_style_is_designed_at_least_at_its_minimum() {
        for (kind, styles) in WIDGET_STYLES {
            for style in *styles {
                let (w, h) = widget_size(kind, style);
                let (min_w, min_h) = widget_min_size(kind, style);
                assert!(w >= min_w && h >= min_h, "{kind}/{style}");
            }
        }
    }

    #[test]
    fn partial_files_take_defaults() -> Result<(), serde_json::Error> {
        let config: Config = serde_json::from_str(
            r#"{"border":{"thickness":14},"bar":{"clock":{"showDate":true}}}"#,
        )?;
        assert_eq!(config.border.thickness, 14.0);
        assert_eq!(config.border.rounding, 25.0);
        assert!(config.bar.clock.show_date);
        assert!(config.bar.clock.show_icon);
        assert_eq!(config.desktop.icon_size, "medium");
        assert_eq!(config.desktop.icon_size_px(), 46);
        assert_eq!(config.bar.entries.len(), 11);
        assert_eq!(config.dashboard.sections.len(), 5);
        assert!(!config.dashboard.sections.iter().any(|id| id == "terminal"));
        Ok(())
    }

    #[test]
    fn custom_desktop_icon_size_is_clamped_to_supported_range() {
        let mut config = Config::default();
        config.desktop.icon_size = "custom".into();
        config.desktop.custom_icon_size = 100;

        let config = config.sanitized();

        assert_eq!(config.desktop.icon_size_px(), 64);
    }

    #[test]
    fn desktop_icon_presets_resolve_to_their_sizes() {
        let small = Desktop {
            icon_size: "small".into(),
            ..Desktop::default()
        };
        assert_eq!(small.icon_size_px(), 32);
        let large = Desktop {
            icon_size: "large".into(),
            ..Desktop::default()
        };
        assert_eq!(large.icon_size_px(), 64);
    }

    #[test]
    fn unknown_desktop_icon_size_uses_the_legacy_medium_size() {
        let mut config = Config::default();
        config.desktop.icon_size = "unknown".into();
        config.desktop.custom_icon_size = 4;

        let config = config.sanitized();

        assert_eq!(config.desktop.icon_size, "medium");
        assert_eq!(config.desktop.icon_size_px(), 46);
        assert_eq!(config.desktop.custom_icon_size, 16);
    }

    #[test]
    fn old_bar_lists_gain_the_weather_item() -> Result<(), serde_json::Error> {
        let config: Config = serde_json::from_str(
            r#"{"bar":{"entries":[{"id":"logo"},{"id":"clock"},{"id":"power","enabled":false}]}}"#,
        )?;
        let mut config = config.sanitized();
        let ids: Vec<&str> = config.bar.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["logo", "music", "weather", "clock", "power"]);
        assert!(config.bar.entries[1].enabled);
        assert!(!config.bar.entries[2].enabled);
        // Once there, it stays where the user put it.
        config.bar.entries.swap(2, 0);
        let config = config.sanitized();
        assert_eq!(config.bar.entries.len(), 5);
        assert_eq!(config.bar.entries[0].id, "weather");
        Ok(())
    }

    #[test]
    fn round_trips() -> Result<(), serde_json::Error> {
        let config = Config::default();
        let back: Config = serde_json::from_str(&serde_json::to_string(&config)?)?;
        assert_eq!(back, config);
        Ok(())
    }

    #[test]
    fn custom_desktop_icon_size_round_trips_through_shell_json() -> Result<(), serde_json::Error> {
        let mut config = Config::default();
        config.desktop.icon_size = "custom".into();
        config.desktop.custom_icon_size = 37;

        let saved = serde_json::to_value(&config)?;
        assert_eq!(saved["desktop"]["iconSize"], "custom");
        assert_eq!(saved["desktop"]["customIconSize"], 37);
        let loaded: Config = serde_json::from_value(saved)?;
        assert_eq!(loaded.desktop, config.desktop);
        Ok(())
    }

    #[test]
    fn sanitizes_out_of_range_values() {
        let mut config = Config::default();
        config.border.thickness = 500.0;
        config.appearance.anim_scale = -1.0;
        config.dashboard.scale = 9.0;
        config.dashboard.lyrics_animation = "spin".into();
        config.appearance.neon_speed = 99.0;
        config.appearance.neon_width = 0.0;
        config.appearance.neon_height = 99.0;
        config.appearance.neon_expand = -2.0;
        config.appearance.neon_intensity = 99.0;
        let config = config.sanitized();
        assert_eq!(config.border.thickness, 60.0);
        assert_eq!(config.appearance.anim_scale, 0.0);
        assert_eq!(config.dashboard.scale, 1.5);
        assert_eq!(config.dashboard.lyrics_animation, "sweep");
        assert_eq!(config.appearance.neon_speed, 4.0);
        assert_eq!(config.appearance.neon_width, 0.25);
        assert_eq!(config.appearance.neon_height, 4.0);
        assert_eq!(config.appearance.neon_expand, 0.0);
        assert_eq!(config.appearance.neon_intensity, 2.0);
    }

    #[test]
    fn the_keyboard_switcher_turns_on_once() {
        let off = |version| {
            let mut config = Config {
                version,
                ..Config::default()
            };
            for entry in &mut config.bar.status_icons {
                entry.enabled = false;
            }
            config.sanitized()
        };
        // Saved by an older version: on, and saved as this one.
        let config = off(2);
        assert!(config.keyboard_switcher());
        assert_eq!(config.version, CURRENT_VERSION);
        // Turned off by the user since: it stays off.
        assert!(!off(CURRENT_VERSION).keyboard_switcher());
    }

    #[test]
    fn the_control_centre_takes_the_status_icons_once() {
        let saved = |version, session: bool| {
            let mut config = Config {
                version,
                ..Config::default()
            };
            config.session.enabled = session;
            for entry in &mut config.bar.status_icons {
                entry.enabled = true;
            }
            for entry in &mut config.bar.entries {
                entry.enabled = entry.id != "power";
            }
            config.sanitized()
        };
        let on = |config: &Config| {
            let icons = config.bar.status_icons.iter().filter(|e| e.enabled);
            icons.map(|e| e.id.clone()).collect::<Vec<_>>()
        };
        let power = |config: &Config| {
            let mut entries = config.bar.entries.iter();
            entries.any(|e| e.id == "power" && e.enabled)
        };
        let config = saved(3, true);
        assert_eq!(on(&config), ["kbLayout", "battery"]);
        assert!(power(&config));
        // Brought back by the user since: they stay. And without the control
        // centre they are the only way to the Wi-Fi.
        assert_eq!(on(&saved(CURRENT_VERSION, true)).len(), 7);
        let without = saved(3, false);
        assert_eq!(on(&without).len(), 7);
        assert!(!power(&without));
    }

    #[test]
    fn volume_icon_opens_mixer_is_off_by_default_and_round_trips() -> Result<(), serde_json::Error>
    {
        let config = Config::default();
        assert!(!config.osd.volume_icon_opens_mixer);
        assert!(!config.clone().sanitized().osd.volume_icon_opens_mixer);
        let mut on = config;
        on.osd.volume_icon_opens_mixer = true;
        let saved = serde_json::to_value(&on)?;
        assert_eq!(saved["osd"]["volumeIconOpensMixer"], true);
        let loaded: Config = serde_json::from_value(saved)?;
        assert_eq!(loaded.osd, on.osd);
        Ok(())
    }

    #[test]
    fn opening_the_mixer_from_the_volume_icon_turns_the_audio_icon_on() {
        let mut config = Config::default();
        config.osd.volume_icon_opens_mixer = true;
        assert!(
            !config
                .bar
                .status_icons
                .iter()
                .find(|e| e.id == "audio")
                .is_some_and(|e| e.enabled)
        );
        let config = config.sanitized();
        assert!(
            config
                .bar
                .status_icons
                .iter()
                .any(|e| e.id == "audio" && e.enabled)
        );
        assert!(
            config
                .bar
                .entries
                .iter()
                .any(|e| e.id == "statusIcons" && e.enabled)
        );
    }

    #[test]
    fn the_volume_icon_keeps_its_place_and_missing_ones_join() {
        // Existing icon: turns on where it was, without reordering the rest.
        let mut config = Config::default();
        config.osd.volume_icon_opens_mixer = true;
        let before: Vec<String> = config
            .bar
            .status_icons
            .iter()
            .map(|e| e.id.clone())
            .collect();
        let config = config.sanitized();
        let after: Vec<String> = config
            .bar
            .status_icons
            .iter()
            .map(|e| e.id.clone())
            .collect();
        assert_eq!(before, after);
        let Some(audio) = config.bar.status_icons.iter().position(|e| e.id == "audio") else {
            panic!("the audio icon should still be listed");
        };
        assert!(config.bar.status_icons[audio].enabled);
        let Some(lock) = config
            .bar
            .status_icons
            .iter()
            .position(|e| e.id == "lockStatus")
        else {
            panic!("the lock indicator should still be listed");
        };
        assert_eq!(audio, lock + 1);

        // Missing icon and missing item: both join, on.
        let mut config = Config::default();
        config.osd.volume_icon_opens_mixer = true;
        config.bar.status_icons.retain(|e| e.id != "audio");
        config.bar.entries.retain(|e| e.id != "statusIcons");
        let config = config.sanitized();
        let Some(lock) = config
            .bar
            .status_icons
            .iter()
            .position(|e| e.id == "lockStatus")
        else {
            panic!("the lock indicator should be listed");
        };
        assert_eq!(config.bar.status_icons[lock + 1].id, "audio");
        assert!(config.bar.status_icons[lock + 1].enabled);
        let Some(statuses) = config
            .bar
            .entries
            .iter()
            .position(|e| e.id == "statusIcons")
        else {
            panic!("the status icons item should join the bar");
        };
        assert!(config.bar.entries[statuses].enabled);
        // Before the clock, where the bar's items put it by default.
        let Some(clock) = config.bar.entries.iter().position(|e| e.id == "clock") else {
            panic!("the clock should be listed");
        };
        assert!(statuses < clock);

        // No lock status: at the start.
        let mut config = Config::default();
        config.osd.volume_icon_opens_mixer = true;
        config
            .bar
            .status_icons
            .retain(|e| e.id != "audio" && e.id != "lockStatus");
        let config = config.sanitized();
        assert_eq!(config.bar.status_icons[0].id, "audio");
        assert!(config.bar.status_icons[0].enabled);

        // A status icons item the user had switched off comes back on.
        let mut config = Config::default();
        config.osd.volume_icon_opens_mixer = true;
        for entry in &mut config.bar.entries {
            if entry.id == "statusIcons" {
                entry.enabled = false;
            }
        }
        assert!(
            config
                .sanitized()
                .bar
                .entries
                .iter()
                .any(|e| e.id == "statusIcons" && e.enabled)
        );
    }

    #[test]
    fn the_volume_icon_option_leaves_the_bar_alone_when_off_or_without_mixer() {
        let unchanged = |config: &Config| {
            config
                .bar
                .status_icons
                .iter()
                .all(|e| e.id != "audio" || !e.enabled)
                && config
                    .bar
                    .entries
                    .iter()
                    .all(|e| e.id != "statusIcons" || e.enabled)
        };
        let mut config = Config::default();
        config.bar.entries.retain(|e| e.id != "statusIcons");
        let off = config.clone().sanitized();
        assert!(unchanged(&off));
        assert!(off.bar.entries.iter().all(|e| e.id != "statusIcons"));

        let mut without_mixer = config.clone();
        without_mixer.osd.enable_mixer = false;
        without_mixer.osd.volume_icon_opens_mixer = true;
        let config = without_mixer.sanitized();
        assert!(unchanged(&config));
        assert!(config.bar.entries.iter().all(|e| e.id != "statusIcons"));
        assert!(
            config
                .bar
                .status_icons
                .iter()
                .all(|e| e.id != "audio" || !e.enabled)
        );
    }

    #[test]
    fn patch_merges_nested_objects() -> Result<(), ConfigError> {
        let dir = env::temp_dir().join(format!("norbanner-config-test-{}", std::process::id()));
        let path = dir.join("shell.json");
        let _ = fs::remove_file(&path);
        save(&path, &Config::default())?;
        let config = patch(
            &path,
            serde_json::json!({"bar": {"clock": {"showSeconds": true}}}),
        )?;
        assert!(config.bar.clock.show_seconds);
        assert!(config.bar.clock.show_icon);
        assert!(config.bar.persistent);
        let _ = fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn patch_changes_the_bar_side_without_losing_the_rest() -> Result<(), ConfigError> {
        let dir =
            env::temp_dir().join(format!("norbanner-config-side-test-{}", std::process::id()));
        let path = dir.join("shell.json");
        let _ = fs::remove_file(&path);
        save(&path, &Config::default())?;
        let config = patch(&path, serde_json::json!({"bar": {"side": "bottom"}}))?;
        assert_eq!(config.bar.side, Side::Bottom);
        assert!(config.bar.persistent);
        let _ = fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn parses_hex() {
        assert_eq!(parse_hex("#9ccbfb"), Some(0x9ccbfb));
        assert_eq!(parse_hex("zz"), None);
    }

    #[test]
    fn bar_monitors_default_to_every_monitor() {
        let config = Config::default();
        assert_eq!(config.bar.monitors.mode, BarMonitorsMode::All);
        assert!(config.bar.monitors.selected.is_empty());
        let monitors = [("a", true), ("b", false), ("c", false)];
        assert_eq!(config.bar.monitors.visible(&monitors), [true, true, true]);
    }

    #[test]
    fn bar_monitors_primary_mode_shows_only_the_primary() {
        let monitors = [("a", false), ("b", true), ("c", false)];
        let bar = BarMonitors {
            mode: BarMonitorsMode::Primary,
            selected: vec!["c".into()],
        };
        assert_eq!(bar.visible(&monitors), [false, true, false]);
        // No primary reported: the first monitor stands in.
        assert_eq!(bar.visible(&[("a", false), ("b", false)]), [true, false]);
        assert!(bar.visible(&[]).is_empty());
    }

    #[test]
    fn bar_monitors_selected_mode_shows_only_the_chosen_ones_present() {
        let monitors = [("a", true), ("b", false), ("c", false)];
        let bar = BarMonitors {
            mode: BarMonitorsMode::Selected,
            selected: vec!["B".into(), "c".into(), "gone".into()],
        };
        assert_eq!(bar.visible(&monitors), [false, true, true]);
        // The primary is not forced on when another chosen monitor is here.
        let only_secondary = BarMonitors {
            mode: BarMonitorsMode::Selected,
            selected: vec!["c".into()],
        };
        assert_eq!(only_secondary.visible(&monitors), [false, false, true]);
    }

    #[test]
    fn bar_monitors_selected_mode_falls_back_to_the_primary() {
        let monitors = [("a", false), ("b", true), ("c", false)];
        // Empty list: the bar still shows on the primary.
        let empty = BarMonitors {
            mode: BarMonitorsMode::Selected,
            selected: Vec::new(),
        };
        assert_eq!(empty.visible(&monitors), [false, true, false]);
        // Chosen monitors are all disconnected.
        let disconnected = BarMonitors {
            mode: BarMonitorsMode::Selected,
            selected: vec!["gone".into(), "also-gone".into()],
        };
        assert_eq!(disconnected.visible(&monitors), [false, true, false]);
    }

    #[test]
    fn bar_monitors_round_trip_and_tidy_selected_ids() -> Result<(), serde_json::Error> {
        let config: Config = serde_json::from_str(
            r#"{"bar":{"monitors":{"mode":"selected","selected":[" b ","","b","a"]}}}"#,
        )?;
        assert_eq!(config.bar.monitors.mode, BarMonitorsMode::Selected);
        let config = config.sanitized();
        assert_eq!(config.bar.monitors.selected, ["b", "a"]);
        let saved = serde_json::to_value(&config)?;
        assert_eq!(saved["bar"]["monitors"]["mode"], "selected");
        assert_eq!(
            saved["bar"]["monitors"]["selected"],
            serde_json::json!(["b", "a"])
        );
        let back: Config = serde_json::from_value(saved)?;
        assert_eq!(back.bar.monitors, config.bar.monitors);
        Ok(())
    }

    #[test]
    fn bar_default_title_defaults_trims_and_falls_back() -> Result<(), serde_json::Error> {
        // Default, and partial files that do not name it yet.
        assert_eq!(Config::default().bar.default_title, DEFAULT_BAR_TITLE);
        let legacy: Config = serde_json::from_str(r#"{"bar":{"persistent":false}}"#)?;
        assert_eq!(legacy.bar.default_title, DEFAULT_BAR_TITLE);
        // Surrounding spaces are dropped, and the trimmed value round-trips.
        let parsed: Config = serde_json::from_str(r#"{"bar":{"defaultTitle":"  My PC  "}}"#)?;
        let config = parsed.sanitized();
        assert_eq!(config.bar.default_title, "My PC");
        let saved = serde_json::to_value(&config)?;
        assert_eq!(saved["bar"]["defaultTitle"], "My PC");
        let back: Config = serde_json::from_value(saved)?;
        assert_eq!(back.bar.default_title, "My PC");
        // Empty or whitespace-only goes back to the project's name.
        for blank in ["", "   ", "\t\n"] {
            let mut config = Config::default();
            config.bar.default_title = blank.into();
            assert_eq!(config.sanitized().bar.default_title, DEFAULT_BAR_TITLE);
        }
        Ok(())
    }

    #[test]
    fn confirm_power_defaults_to_on_and_survives_a_round_trip() -> Result<(), serde_json::Error> {
        let config = Config::default();
        assert!(config.session.confirm_power);
        let saved = serde_json::to_value(&config)?;
        assert_eq!(saved["session"]["confirmPower"], serde_json::json!(true));
        let mut off = Config::default();
        off.session.confirm_power = false;
        let saved = serde_json::to_value(&off)?;
        assert_eq!(saved["session"]["confirmPower"], serde_json::json!(false));
        let back: Config = serde_json::from_value(saved)?;
        assert_eq!(back.session, off.session);
        // A file saved before the option exists takes the default.
        let old: Config = serde_json::from_str(r#"{"session":{"enabled":true}}"#)?;
        assert!(old.session.confirm_power);
        Ok(())
    }
}
