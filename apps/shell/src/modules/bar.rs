//! The vertical bar on the left edge.
//!
//! Its look is Norbanner's own: two gradient orbs (the logo and power) close
//! the bar at each end; workspaces are numbered orbs, the current one glowing
//! in the wallpaper's colours, each with tiles for the apps on it; a record
//! disc for what is playing, with its progress ring; large gradient clock
//! digits; and a battery drawn as a capsule of liquid. Everything takes its
//! colours from the Material You scheme.

use std::time::Instant;

use norbanner_core::{
    anim::{Anim, Curve},
    geom::Rect,
};
use norbanner_shell::status::Network;
use norbanner_theme::Color;

use crate::{
    actions::Action,
    icons,
    layout::{self, Item, Justify},
    render::paint::TextStyle,
    state::{DesktopApp, image_key},
    ui::Ui,
};

/// Per-screen bar state that outlives a frame.
pub struct BarState {
    /// Where the active app's selector sits, relative to the workspace
    /// island; it slides between tiles.
    selector: Anim,
    selector_shown: bool,
    /// The current workspace's app tiles last frame, for the windows panel.
    pub app_tiles: Vec<(Rect, DesktopApp)>,
    /// The tray button last frame, for the background apps bubble.
    pub tray: Option<Rect>,
    /// The network icon last frame, for the Wi-Fi panel.
    pub network: Option<Rect>,
    /// The Bluetooth icon last frame, for the Bluetooth panel.
    pub bluetooth: Option<Rect>,
    /// The keyboard language last frame, for its bubble.
    pub keyboard: Option<Rect>,
    /// The battery icon last frame, for the battery panel.
    pub battery: Option<Rect>,
    /// The power button (the user's picture) last frame, for the session
    /// bubble.
    pub power: Option<Rect>,
    /// The app folders' tiles last frame (with each folder's place), and
    /// the + that makes one.
    pub folder_tiles: Vec<(Rect, usize)>,
    pub add_folder: Option<Rect>,
    /// The folder whose bubble is open (or closing), or [`MORE`].
    pub folder_open: Option<usize>,
    /// The apps there was no room for, each with its desktop: the [`MORE`]
    /// bubble shows them.
    pub hidden: Vec<(usize, DesktopApp)>,
}

/// The place, among the app folders', of the button that shows the apps the
/// bar has no room for.
pub const MORE: usize = usize::MAX;

/// Each desktop's apps as this bar shows them.
type Apps = [Vec<DesktopApp>];

impl Default for BarState {
    fn default() -> Self {
        Self {
            selector: Anim::new(0.0),
            selector_shown: false,
            app_tiles: Vec::new(),
            tray: None,
            network: None,
            bluetooth: None,
            keyboard: None,
            battery: None,
            power: None,
            folder_tiles: Vec::new(),
            add_folder: None,
            folder_open: None,
            hidden: Vec::new(),
        }
    }
}

impl BarState {
    pub fn animating(&self, now: Instant) -> bool {
        self.selector.animating(now)
    }

    /// Forgets where its items were last drawn: for a screen whose bar is
    /// hidden, so none of its hover spots or drop targets linger.
    pub fn clear(&mut self) {
        self.app_tiles.clear();
        self.tray = None;
        self.network = None;
        self.bluetooth = None;
        self.keyboard = None;
        self.battery = None;
        self.power = None;
        self.folder_tiles.clear();
        self.add_folder = None;
        self.folder_open = None;
        self.hidden.clear();
    }
}

/// The bar's full width for these tokens and border.
pub fn width(ui_inner: f32, border: f32, padding_small: f32) -> f32 {
    ui_inner + padding_small.max(border) * 2.0
}

enum Entry {
    Logo,
    Workspaces,
    Spacer,
    ActiveWindow,
    Tray,
    Weather,
    Clock,
    StatusIcons,
    Power,
    Music,
}

fn entry(id: &str) -> Option<Entry> {
    Some(match id {
        "logo" => Entry::Logo,
        "workspaces" => Entry::Workspaces,
        "spacer" => Entry::Spacer,
        "activeWindow" => Entry::ActiveWindow,
        "tray" => Entry::Tray,
        "weather" => Entry::Weather,
        "clock" => Entry::Clock,
        "statusIcons" => Entry::StatusIcons,
        "power" => Entry::Power,
        "music" => Entry::Music,
        _ => return None,
    })
}

/// What the bar leaves out when the screen is too short for everything.
/// The open apps go last: first the weekday and the tray button, then fewer
/// app tiles. Weather stays visible because it is a configured bar item.
#[derive(Clone, Copy, Debug)]
struct Fit {
    max_tiles: usize,
    no_tray: bool,
    no_weekday: bool,
}

impl Fit {
    /// From roomiest to tightest.
    fn levels(max_tiles: usize) -> Vec<Self> {
        let full = Self {
            max_tiles,
            no_tray: false,
            no_weekday: false,
        };
        let mut levels = vec![
            full,
            Self {
                no_weekday: true,
                ..full
            },
            Self {
                no_weekday: true,
                no_tray: true,
                ..full
            },
        ];
        let tightest = levels[levels.len() - 1];
        for tiles in (0..max_tiles).rev() {
            levels.push(Self {
                max_tiles: tiles,
                ..tightest
            });
        }
        levels
    }
}

/// The two accent colours every gradient runs between.
fn accents(ui: &Ui) -> (Color, Color) {
    (ui.pal.primary, ui.pal.tertiary)
}

/// The bar's long axis: vertical on the left and right edges, horizontal on
/// the top and bottom ones.
use layout::Axis as Along;

pub fn draw(ui: &mut Ui, bar: Rect, state: &mut BarState, monitor: isize) {
    let t = *ui.t;
    let inner = t.bar_inner;
    let along = Along::of(bar);
    let (cross_start, cross_len) = along.cross(bar);
    let cross = cross_start + (cross_len - inner) / 2.0;
    let entries: Vec<Entry> = ui
        .config
        .bar
        .entries
        .iter()
        .filter(|e| e.enabled)
        .filter_map(|e| entry(&e.id))
        .collect();

    // Heights of fixed entries. The active window takes what its name
    // needs (up to what is left); spacers share the rest. Entries with
    // nothing to show take no room at all.
    let active_natural = {
        let style = TextStyle::new(t.font.normal).weight(600.0);
        let (w, _) = ui.p.measure(&active_label(ui), style);
        // A little slack: text laid out at exactly its width gets ellipsised.
        w + 6.0
    };
    let has_active = entries.iter().any(|e| matches!(e, Entry::ActiveWindow));
    let vertical = matches!(along, Along::Vertical);
    let weather_len = if entries.iter().any(|e| matches!(e, Entry::Weather)) {
        super::weather::chip_length(ui, vertical)
    } else {
        0.0
    };
    let spacing = t.spacing.medium;
    let centered = ui.config.bar.centered;
    let v_padding = t.padding.large;
    let apps = ui.state.bar_apps(ui.config, monitor);
    let music_len = if entries.iter().any(|e| matches!(e, Entry::Music)) {
        music_length(ui, vertical)
    } else {
        0.0
    };
    let heights_for = |fit: Fit| -> Vec<Option<f32>> {
        entries
            .iter()
            .map(|e| match e {
                // Gathered in the middle: no room between the items.
                Entry::Spacer if centered => Some(0.0),
                Entry::Spacer | Entry::ActiveWindow => None,
                Entry::Music => Some(music_len),
                Entry::Logo => Some(inner),
                Entry::Workspaces => Some(workspaces_height(ui, &apps, fit)),
                Entry::Tray => Some(if fit.no_tray { 0.0 } else { inner * 0.6 }),
                Entry::Weather => Some(weather_len),
                Entry::Clock => Some(clock_height(ui, fit)),
                Entry::StatusIcons => Some(status_height(ui, along)),
                Entry::Power => Some(inner),
            })
            .collect()
    };
    // The app's name at an end of the bar with a spacer beside it (the
    // icons and the name swapped): the name takes that spacer's room and
    // sits in the middle of the gap, not against the edge.
    let last = entries.len().saturating_sub(1);
    let absorbed = if centered || entries.len() < 2 {
        None
    } else if matches!(entries[0], Entry::ActiveWindow) && matches!(entries[1], Entry::Spacer) {
        Some(1)
    } else if matches!(entries[last], Entry::ActiveWindow)
        && matches!(entries[last - 1], Entry::Spacer)
    {
        Some(last - 1)
    } else {
        None
    };
    // Each entry as a flex item: a fixed length, or a share of the rest.
    let items_for = |heights: &[Option<f32>], active_h: f32| -> Vec<Item> {
        entries
            .iter()
            .zip(heights)
            .enumerate()
            .map(|(n, (entry, height))| match (entry, height) {
                _ if absorbed == Some(n) => Item::fixed(0.0),
                (_, Some(h)) => Item::fixed(*h),
                (Entry::ActiveWindow, None) if absorbed.is_some() => Item::grow(1.0),
                (Entry::ActiveWindow, None) => Item::fixed(active_h),
                _ => Item::grow(1.0),
            })
            .collect()
    };
    let fixed_for = |heights: &[Option<f32>]| layout::needed(&items_for(heights, 0.0), spacing);
    // The app's name counts when choosing what to leave out (up to a
    // reasonable length), so it is not the first thing squeezed.
    let wanted_name = if has_active {
        active_natural.min(t.bar_inner * 4.0) + spacing
    } else {
        0.0
    };
    // The roomiest layout that fits.
    let available = along.span(bar).1 - v_padding * 2.0;
    let levels = Fit::levels(ui.config.bar.workspaces.max_window_icons as usize);
    let (fit, heights) = levels
        .iter()
        .map(|&fit| (fit, heights_for(fit)))
        .find(|(_, heights)| fixed_for(heights) + wanted_name <= available)
        .unwrap_or_else(|| {
            let fit = levels[levels.len() - 1];
            (fit, heights_for(fit))
        });
    let fixed = fixed_for(&heights);
    let left = (available - fixed).max(0.0);
    let active_h = if has_active {
        active_natural.min(left)
    } else {
        0.0
    };
    let items = items_for(&heights, active_h);
    let slots = layout::flex(
        &items,
        along.span(bar).0 + v_padding,
        available,
        spacing,
        if centered {
            Justify::Center
        } else {
            Justify::Start
        },
    );

    // Scrolling: workspaces over the workspace island, volume over the
    // first half, brightness over the second.
    let (first_half, second_half) = match along {
        Along::Vertical => (
            Rect::new(bar.x, bar.y, bar.w, bar.h / 2.0),
            Rect::new(bar.x, bar.y + bar.h / 2.0, bar.w, bar.h / 2.0),
        ),
        Along::Horizontal => (
            Rect::new(bar.x, bar.y, bar.w / 2.0, bar.h),
            Rect::new(bar.x + bar.w / 2.0, bar.y, bar.w / 2.0, bar.h),
        ),
    };
    if ui.config.bar.scroll_actions.volume {
        ui.scroll(first_half, Action::VolumeStep(0));
    }
    if ui.config.bar.scroll_actions.brightness {
        ui.scroll(second_half, Action::BrightnessStep(monitor, 0));
    }

    state.app_tiles.clear();
    state.folder_tiles.clear();
    state.hidden.clear();
    state.add_folder = None;
    state.tray = None;
    state.network = None;
    state.bluetooth = None;
    state.keyboard = None;
    state.battery = None;
    state.power = None;
    // The items sit in the frame itself, whole or gathered in the middle:
    // the bar is one with it, with no pane, edge or island of its own.
    for (entry, slot) in entries.iter().zip(&slots) {
        let Some(slot) = *slot else { continue };
        let rect = along.rect(slot, (cross, inner));
        match entry {
            Entry::Logo => logo(ui, rect),
            Entry::Workspaces => {
                workspaces(ui, rect, state, &apps, fit, along, monitor);
            }
            Entry::Spacer => {}
            Entry::ActiveWindow => active_window(ui, rect, along),
            Entry::Tray => {
                state.tray = Some(rect);
                tray(ui, rect);
            }
            Entry::Weather => super::weather::chip(ui, rect, vertical),
            Entry::Clock => clock(ui, rect, fit, along),
            Entry::StatusIcons => status_icons(ui, rect, state, along),
            Entry::Power => {
                state.power = Some(rect);
                power_button(ui, rect);
            }
            Entry::Music => music(ui, rect, along),
        }
    }
}

/// The corners of the apps' group: squarer than a pill, so the tiles inside
/// read as tiles.
fn group_radius(t: &crate::tokens::Tokens, rect: Rect) -> f32 {
    t.rounding.medium.min(rect.w / 2.0)
}

/// How long the music item is: its cover, words and button along a top or
/// bottom bar; nothing on a side bar or while nothing plays.
fn music_length(ui: &Ui, vertical: bool) -> f32 {
    // Only on a top or bottom bar: a side bar has no room for it.
    if vertical || ui.state.media.is_none() {
        return 0.0;
    }
    // Room for previous, play/pause and next too.
    ui.t.bar_inner * 7.6
}

/// Three little bars dancing to what plays: the sound when it is analysed,
/// otherwise a gentle dance; still while paused.
pub fn equalizer(ui: &mut Ui, eq: Rect, main: Color, playing: bool) {
    const BARS: usize = 3;
    let sound = ui.state.spectrum;
    let clock = ui
        .now
        .duration_since(*EQ_START.get_or_init(Instant::now))
        .as_secs_f32();
    for k in 0..BARS {
        let v = if !playing {
            0.2
        } else if sound.level > 0.01 {
            sound.bands[[3, 14, 30][k]].clamp(0.15, 1.0)
        } else {
            0.35 + 0.3 * (clock * (5.0 + k as f32 * 1.7) + k as f32).sin().abs()
        };
        let bw = eq.w / (BARS as f32 * 1.6);
        let h = eq.h * v;
        let x = eq.x + k as f32 * bw * 1.6;
        ui.p.rect(Rect::new(x, eq.bottom() - h, bw, h), bw / 2.0, main);
    }
}

/// The song playing: its cover (with a little equalizer while it plays),
/// title and artist, play/pause, and its progress as a thin line. A click
/// on it brings the player forward.
fn music(ui: &mut Ui, rect: Rect, along: Along) {
    let Some(track) = ui.state.media.clone() else {
        return;
    };
    let t = *ui.t;
    let pal = *ui.pal;
    let now = ui.now;
    let main = ui.state.cover_color.unwrap_or(pal.primary);
    let progress = track
        .timeline
        .map(|line| line.position_at(now).as_secs_f32() / line.duration.as_secs_f32().max(1.0));
    let side = rect.w.min(rect.h);
    let cover = Rect::new(rect.x, rect.y + (rect.h - side) / 2.0, side, side);
    let radius = side * 0.28;
    let hovered = ui.hovered(rect);
    let art_key = image_key(&format!(
        "barcover:{}:{}",
        track.title,
        track.artwork.as_ref().map_or(0, |a| a.width)
    ));
    let draw_cover = |ui: &mut Ui, r: Rect| match track.artwork.clone() {
        Some(art) => ui.p.image(art_key, &art, r, radius),
        None => {
            ui.p.rect(r, radius, main.with_alpha(0.85));
            ui.p.icon(
                icons::MUSIC_NOTE,
                r.center().0,
                r.center().1,
                r.w * 0.5,
                1.0,
                pal.on_primary,
            );
        }
    };
    if matches!(along, Along::Vertical) {
        return;
    }
    // A soft glass pill under it all; it lights up under the pointer.
    let lit = if hovered { 0.12 } else { 0.06 };
    ui.p.rect(rect, rect.h / 2.0, pal.on_surface.with_alpha(lit));
    let art = cover.inset(side * 0.12);
    draw_cover(ui, art);
    // The equalizer beside the cover: the sound when it is analysed,
    // otherwise a gentle dance; still while paused.
    let eq_w = side * 0.32;
    let eq = Rect::new(
        art.right() + side * 0.18,
        rect.y + side * 0.3,
        eq_w,
        side * 0.4,
    );
    equalizer(ui, eq, main, track.playing);
    // The words, then previous, play/pause and next.
    let small = side * 0.78;
    let next = Rect::new(
        rect.right() - small - side * 0.12,
        rect.y + (side - small) / 2.0,
        small,
        small,
    );
    let button = Rect::new(next.x - side, rect.y, side, side);
    let previous = Rect::new(button.x - small, next.y, small, small);
    let text_x = eq.right() + side * 0.22;
    let text_w = (previous.x - text_x - 4.0).max(0.0);
    let two_lines = rect.h >= 30.0;
    if two_lines {
        let line = rect.h * 0.36;
        ui.p.text(
            &track.title,
            Rect::new(text_x, rect.y + rect.h * 0.13, text_w, line),
            TextStyle::new(t.font.small).weight(650.0),
            pal.on_surface,
        );
        ui.p.text(
            &track.artist,
            Rect::new(text_x, rect.y + rect.h * 0.13 + line, text_w, line),
            TextStyle::new(t.font.small * 0.92),
            pal.on_surface_variant,
        );
    } else {
        ui.p.text(
            &format!("{} · {}", track.title, track.artist),
            Rect::new(text_x, rect.y, text_w, rect.h),
            TextStyle::new(t.font.small).weight(600.0),
            pal.on_surface,
        );
    }
    ui.click(
        Rect::new(rect.x, rect.y, previous.x - rect.x, rect.h),
        Action::OpenPlayer,
    );
    // Skipping back and forward, dimmed when the player can't.
    for (r, glyph, can, control) in [
        (
            previous,
            icons::SKIP_PREVIOUS,
            track.previous,
            crate::media::Control::Previous,
        ),
        (
            next,
            icons::SKIP_NEXT,
            track.next,
            crate::media::Control::Next,
        ),
    ] {
        if can && ui.hovered(r) {
            ui.p.circle(
                r.center().0,
                r.center().1,
                r.w * 0.42,
                pal.on_surface.with_alpha(0.1),
            );
        }
        ui.p.icon(
            glyph,
            r.center().0,
            r.center().1,
            r.w * 0.55,
            1.0,
            pal.on_surface.with_alpha(if can { 0.9 } else { 0.3 }),
        );
        if can {
            ui.click(r, Action::Media(control));
        }
    }
    let button_hovered = ui.hovered(button);
    if button_hovered {
        ui.p.circle(
            button.center().0,
            button.center().1,
            side * 0.38,
            pal.on_surface.with_alpha(0.1),
        );
    }
    ui.p.icon(
        if track.playing {
            icons::PAUSE
        } else {
            icons::PLAY_ARROW
        },
        button.center().0,
        button.center().1,
        side * 0.55,
        1.0,
        pal.on_surface,
    );
    if track.toggle {
        ui.click(button, Action::Media(crate::media::Control::PlayPause));
    }
    // The progress, a thin line along the bottom of the pill.
    if let Some(progress) = progress {
        let inset = rect.h / 2.0;
        let y = rect.bottom() - 2.5;
        let w = rect.w - inset * 2.0;
        ui.p.rect(
            Rect::new(rect.x + inset, y, w, 1.5),
            0.75,
            pal.on_surface.with_alpha(0.12),
        );
        ui.p.rect(
            Rect::new(rect.x + inset, y, w * progress.clamp(0.0, 1.0), 1.5),
            0.75,
            main,
        );
    }
}

static EQ_START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// The logo, on its own (no background): the image set in `bar.logo`, or
/// Norbanner's. It grows a little under the pointer. Click: the launcher.
fn logo(ui: &mut Ui, rect: Rect) {
    let hovered = ui.hovered(rect);
    ui.click(rect, Action::ToggleLauncher);
    let side = rect.w.min(rect.h) * if hovered { 0.92 } else { 0.82 };
    let image = rect.centered(side, side);
    if let Some(logo) = ui.state.logo.clone() {
        ui.p.image_fit(image_key(&format!("logo:{}", logo.width)), &logo, image);
    } else {
        let (cx, cy) = rect.center();
        let colour = ui.pal.primary;
        ui.p.icon(icons::DEPLOYED_CODE, cx, cy, side * 0.8, 1.0, colour);
    }
}

/// The workspaces holding windows, in order. A new one appears as soon as
/// something opens on it.
fn visible_desktops(apps: &Apps) -> Vec<usize> {
    apps.iter()
        .enumerate()
        .filter(|(_, apps)| !apps.is_empty())
        .map(|(i, _)| i)
        .collect()
}

/// Side of one app tile in a workspace.
fn app_cell(t: &crate::tokens::Tokens) -> f32 {
    (t.bar_inner * 0.72).round()
}

fn apps_shown(ui: &Ui, apps: &Apps, index: usize, fit: Fit) -> usize {
    if !ui.config.bar.workspaces.show_windows {
        return 0;
    }
    apps.get(index)
        .map_or(0, |apps| apps.len().min(fit.max_tiles))
}

/// The apps that do not fit, each with its desktop.
fn apps_hidden(ui: &Ui, apps: &Apps, fit: Fit) -> Vec<(usize, DesktopApp)> {
    if !ui.config.bar.workspaces.show_windows {
        return Vec::new();
    }
    let rest = |(i, list): (usize, &Vec<DesktopApp>)| {
        let rest = list.iter().skip(fit.max_tiles);
        rest.map(|app| (i, app.clone())).collect::<Vec<_>>()
    };
    apps.iter().enumerate().flat_map(rest).collect()
}

fn item_height(ui: &Ui, apps: &Apps, index: usize, fit: Fit) -> f32 {
    let shown = apps_shown(ui, apps, index, fit) as f32;
    (shown * (app_cell(ui.t) + 2.0) - 2.0).max(0.0)
}

fn workspaces_height(ui: &Ui, apps: &Apps, fit: Fit) -> f32 {
    let t = ui.t;
    let groups: Vec<f32> = visible_desktops(apps)
        .iter()
        .map(|&i| item_height(ui, apps, i, fit))
        .filter(|&h| h > 0.0)
        .collect();
    // The app folders and the + after the apps, and the button for those
    // that do not fit.
    let more =
        apps.iter().any(|list| list.len() > fit.max_tiles) && ui.config.bar.workspaces.show_windows;
    let folders = folders_length(ui, more);
    if groups.is_empty() {
        return folders + t.padding.small * 2.0;
    }
    groups.iter().sum::<f32>()
        + group_gap(t) * groups.len() as f32
        + folders
        + t.padding.small * 2.0
}

/// The length the app folders, the + and (with `more`) the button of the
/// hidden apps take along the bar.
fn folders_length(ui: &Ui, more: bool) -> f32 {
    let n = ui.config.bar.folders.len() + 1 + usize::from(more);
    n as f32 * (app_cell(ui.t) + 2.0) - 2.0
}

/// Space between two workspaces' apps, with a divider in it.
fn group_gap(t: &crate::tokens::Tokens) -> f32 {
    t.spacing.medium
}

fn workspaces(
    ui: &mut Ui,
    rect: Rect,
    state: &mut BarState,
    apps: &Apps,
    fit: Fit,
    along: Along,
    monitor: isize,
) {
    let t = *ui.t;
    let pal = *ui.pal;
    let (a, b) = accents(ui);
    let scale = ui.config.appearance.anim();
    // Squarer than a pill, so the tiles inside read as tiles.
    ui.p.rect(rect, group_radius(&t, rect), ui.layer);
    if ui.config.bar.scroll_actions.workspaces {
        ui.scroll(rect, Action::StepDesktop(0));
    }
    let current = ui.state.desktops.current;
    let front = ui.state.active.as_ref().map(|w| w.hwnd);
    let side = app_cell(&t);
    let (cx, cy) = rect.center();
    let start = along.span(rect).0;

    // Lay out each workspace's apps, a divider between workspaces.
    let mut tiles: Vec<(usize, Rect, DesktopApp)> = Vec::new();
    let mut pos = start + t.padding.small;
    let mut first = true;
    for i in visible_desktops(apps) {
        let shown = apps_shown(ui, apps, i, fit);
        if shown == 0 {
            continue;
        }
        if !first {
            let gap = group_gap(&t);
            let divider = match along {
                Along::Vertical => {
                    Rect::new(cx - side * 0.3, pos + gap / 2.0 - 0.75, side * 0.6, 1.5)
                }
                Along::Horizontal => {
                    Rect::new(pos + gap / 2.0 - 0.75, cy - side * 0.3, 1.5, side * 0.6)
                }
            };
            ui.p.rect(divider, 0.75, pal.outline_variant);
            pos += gap;
        }
        first = false;
        for app in apps[i].iter().take(shown).cloned() {
            let tile = match along {
                Along::Vertical => Rect::new(cx - side / 2.0, pos, side, side),
                Along::Horizontal => Rect::new(pos, cy - side / 2.0, side, side),
            };
            tiles.push((i, tile, app));
            pos += side + 2.0;
        }
        pos -= 2.0;
    }
    state.hidden = apps_hidden(ui, apps, fit);
    let more = (!state.hidden.is_empty()).then_some(MORE);
    // The app folders and the +, after a divider, then the hidden apps'.
    let mut folder_tiles: Vec<(usize, Rect)> = Vec::new();
    {
        if !first {
            let gap = group_gap(&t);
            let divider = match along {
                Along::Vertical => {
                    Rect::new(cx - side * 0.3, pos + gap / 2.0 - 0.75, side * 0.6, 1.5)
                }
                Along::Horizontal => {
                    Rect::new(pos + gap / 2.0 - 0.75, cy - side * 0.3, 1.5, side * 0.6)
                }
            };
            ui.p.rect(divider, 0.75, pal.outline_variant);
            pos += gap;
        }
        for k in (0..=ui.config.bar.folders.len()).chain(more) {
            let tile = match along {
                Along::Vertical => Rect::new(cx - side / 2.0, pos, side, side),
                Along::Horizontal => Rect::new(pos, cy - side / 2.0, side, side),
            };
            folder_tiles.push((k, tile));
            pos += side + 2.0;
        }
    }

    // The selector slides to the app in front: a soft tinted square with a
    // short accent bar on the island's edge.
    let target = tiles
        .iter()
        .find(|(_, _, app)| front.is_some_and(|hwnd| app.windows.contains(&hwnd)))
        .map(|(_, tile, _)| *tile)
        .or_else(|| {
            // It is one of those with no room: their button.
            let hidden = |hwnd| state.hidden.iter().any(|(_, a)| a.windows.contains(&hwnd));
            let more = folder_tiles.last().filter(|(k, _)| *k == MORE)?;
            front.is_some_and(hidden).then_some(more.1)
        })
        .map(|tile| match along {
            Along::Vertical => tile.y - rect.y,
            Along::Horizontal => tile.x - rect.x,
        });
    match target {
        Some(at) if !state.selector_shown => {
            state.selector.snap(at);
            state.selector_shown = true;
        }
        Some(at) => state
            .selector
            .set(at, Curve::ExpressiveFastSpatial, scale, ui.now),
        None => state.selector_shown = false,
    }
    if state.selector_shown {
        let at = start + state.selector.value(ui.now);
        let square = match along {
            Along::Vertical => Rect::new(cx - side / 2.0, at, side, side),
            Along::Horizontal => Rect::new(at, cy - side / 2.0, side, side),
        };
        ui.p.rect(square, side * 0.24, a.with_alpha(0.22));
        let accent = match along {
            Along::Vertical => Rect::new(rect.x + 1.5, at + side * 0.25, 3.0, side * 0.5),
            Along::Horizontal => Rect::new(at + side * 0.25, rect.y + 1.5, side * 0.5, 3.0),
        };
        ui.p.rect_gradient(accent, 1.5, a, b);
    }

    // The numbers show on the bar whose apps the keys open.
    let numbers = ui.state.app_numbers && ui.state.numbers_on.is_none_or(|shown| shown == monitor);
    let mut number = 0;
    for (i, tile, app) in tiles {
        let here = i == current;
        let is_front = front.is_some_and(|hwnd| app.windows.contains(&hwnd));
        if here {
            state.app_tiles.push((tile, app.clone()));
        }
        // A pinned app with no window opens it.
        let action = app.action(i);
        let open = !app.windows.is_empty();
        // An open app stands on a tile of its own; a pinned one does not.
        if open && !is_front && here {
            ui.p.rect(tile, side * 0.24, pal.on_surface.with_alpha(0.07));
        }
        let hovered = ui.button(tile, side * 0.24, pal.on_surface, action);
        let icon = tile.inset(side * if hovered { 0.06 } else { 0.1 });
        // Pinned apps that are not open are dimmed a little, and those on
        // other workspaces more.
        let opacity = match (open, here) {
            _ if hovered => 1.0,
            (true, true) => 1.0,
            (false, _) => 0.65,
            (true, false) => 0.5,
        };
        if let Some(image) = ui.state.icons.get(&app.app_id) {
            ui.p.faded(opacity, |p| {
                p.image_fit(image_key(&app.app_id), &image, icon);
            });
        } else {
            let (tx, ty) = tile.center();
            ui.p.circle(tx, ty, side / 6.0, pal.outline);
        }
        // Open, not in front: a dot where the one in front has its line.
        if open && !is_front {
            let dot = match along {
                Along::Vertical => Rect::new(rect.x + 1.5, tile.center().1 - 2.5, 3.0, 5.0),
                Along::Horizontal => Rect::new(tile.center().0 - 2.5, rect.y + 1.5, 5.0, 3.0),
            };
            ui.p.rect(dot, 1.5, pal.on_surface_variant.with_alpha(opacity * 0.8));
        }
        // How many windows it has, unless the numbers of the keys show.
        if app.windows.len() > 1 && !numbers {
            let before = ui.p.opacity;
            ui.p.opacity = before * if here { 1.0 } else { 0.6 };
            windows_badge(ui, tile, app.windows.len());
            ui.p.opacity = before;
        }
        // The Windows key is held: the number that opens it.
        if here {
            number += 1;
            if numbers && number <= 9 {
                let ink = (pal.inverse_surface, pal.inverse_on_surface);
                corner_badge(ui.p, tile, Corner::Top, &number.to_string(), ink);
            }
        }
    }
    folders(ui, state, &folder_tiles, side, a, along);
}

/// What the badge of an app with `windows` windows says.
fn count_label(windows: usize) -> String {
    if windows > 9 {
        "9+".into()
    } else {
        windows.to_string()
    }
}

/// How many windows an app has, on its tile's lower corner.
pub(super) fn windows_badge(ui: &mut Ui, tile: Rect, windows: usize) {
    let ink = (ui.pal.primary, ui.pal.on_primary);
    corner_badge(ui.p, tile, Corner::Bottom, &count_label(windows), ink);
}

/// Which of a tile's right corners a badge sits on.
#[derive(Clone, Copy)]
enum Corner {
    Top,
    Bottom,
}

/// A small pill with a number on a corner of `tile`.
fn corner_badge(
    p: &mut crate::render::Painter,
    tile: Rect,
    corner: Corner,
    text: &str,
    (fill, ink): (Color, Color),
) {
    let h = (tile.h * 0.42).max(11.0);
    let style = TextStyle::new(h * 0.76).weight(700.0).center();
    let w = (p.measure(text, style).0 + h * 0.5).max(h);
    let y = match corner {
        Corner::Top => tile.y - 1.0,
        Corner::Bottom => tile.bottom() - h + 1.0,
    };
    let badge = Rect::new(tile.right() - w + 2.0, y, w, h);
    // A thin shade all around sets it off whatever icon is under it.
    p.rect(
        badge.inset(-1.25),
        h / 2.0 + 1.25,
        crate::modules::clocks::black(0.3),
    );
    p.rect(badge, h / 2.0, fill);
    p.text(text, badge, style, ink);
}

/// The button of the apps there is no room for: an arrow to where their
/// bubble comes out, and how many they are.
fn more_button(ui: &mut Ui, tile: Rect, side: f32, hidden: usize, along: Along) {
    let pal = *ui.pal;
    ui.button(tile, side * 0.24, pal.on_surface, Action::OpenFolder(MORE));
    ui.p.rect(
        tile.inset(side * 0.1),
        side * 0.22,
        pal.surface_container_highest.fade(0.85),
    );
    // Down is the arrow up turned: the font has only that one.
    let (glyph, turn) = match (along, ui.config.bar.side) {
        (Along::Vertical, norbanner_config::Side::Right) => (icons::CHEVRON_LEFT, false),
        (Along::Vertical, _) => (icons::CHEVRON_RIGHT, false),
        (Along::Horizontal, side) => (
            icons::EXPAND_LESS,
            matches!(side, norbanner_config::Side::Top),
        ),
    };
    let (x, y) = tile.center();
    let size = side * 0.62;
    ui.p.rotated(if turn { 180.0 } else { 0.0 }, x, y, |p| {
        p.icon(glyph, x, y, size, 0.0, pal.on_surface);
    });
    windows_badge(ui, tile, hidden);
}

/// The app folders' tiles (up to four of their apps' icons in a square)
/// and the + that makes one.
fn folders(
    ui: &mut Ui,
    state: &mut BarState,
    tiles: &[(usize, Rect)],
    side: f32,
    a: Color,
    along: Along,
) {
    let pal = *ui.pal;
    let count = ui.config.bar.folders.len();
    for &(k, tile) in tiles {
        if k == count {
            state.add_folder = Some(tile);
            ui.button(tile, side * 0.24, pal.on_surface, Action::NewFolder);
            let (x, y) = tile.center();
            ui.p.outline(
                tile.inset(side * 0.14),
                side * 0.2,
                1.2,
                pal.outline.with_alpha(0.6),
            );
            ui.p.icon(
                crate::icons::ADD,
                x,
                y,
                side * 0.5,
                0.0,
                pal.on_surface_variant,
            );
            continue;
        }
        state.folder_tiles.push((tile, k));
        if k == MORE {
            more_button(ui, tile, side, state.hidden.len(), along);
            continue;
        }
        let open = state.folder_open == Some(k) && ui.hovered(tile);
        ui.button(tile, side * 0.24, pal.on_surface, Action::OpenFolder(k));
        let square = tile.inset(side * 0.1);
        ui.p.rect(
            square,
            side * 0.22,
            if open {
                a.with_alpha(0.24)
            } else {
                pal.surface_container_highest.fade(0.85)
            },
        );
        let apps: Vec<String> = ui.config.bar.folders[k]
            .apps
            .iter()
            .take(4)
            .cloned()
            .collect();
        // A little gallery: four places in a square, filled with the first
        // apps' icons.
        let inner = square.inset(side * 0.1);
        let mini = inner.w / 2.0 - 1.0;
        for n in 0..4 {
            let (col, row) = ((n % 2) as f32, (n / 2) as f32);
            let at = Rect::new(
                inner.x + col * (mini + 2.0),
                inner.y + row * (mini + 2.0),
                mini,
                mini,
            );
            let Some(id) = apps.get(n) else {
                // Still empty. A group with no apps at all shows its four
                // places in the accent colour, so it reads as a gallery.
                let (colour, alpha) = if apps.is_empty() {
                    (a, 0.75)
                } else {
                    (pal.on_surface, 0.1)
                };
                ui.p.rect(at.inset(1.0), mini * 0.28, colour.with_alpha(alpha));
                continue;
            };
            if let Some(image) = ui.state.icons.get(id) {
                ui.p.image_fit(image_key(id), &image, at);
            } else {
                let (x, y) = at.center();
                ui.p.circle(x, y, mini / 3.0, pal.outline);
            }
        }
    }
}

/// The active app's name ("Antigravity IDE"), not its window title. Until
/// the name is known, the part of the title after the last " - ", which is
/// where most apps put their own name.
fn app_label(ui: &Ui, active: &crate::state::ActiveWindow) -> String {
    ui.state.icons.name(&active.app_id).unwrap_or_else(|| {
        active
            .title
            .rsplit(" - ")
            .next()
            .unwrap_or(&active.title)
            .trim()
            .to_string()
    })
}

/// What the active-window entry reads: the active app's name, or the
/// configured desktop title on the bare desktop, so the bar is never left
/// empty there.
fn active_label(ui: &Ui) -> String {
    ui.state.active.as_ref().map_or_else(
        || desktop_label(&ui.config.bar.default_title),
        |active| app_label(ui, active),
    )
}

/// The desktop title, trimmed; blank falls back to Norbanner's own name.
fn desktop_label(configured: &str) -> String {
    let title = configured.trim();
    if title.is_empty() {
        norbanner_config::DEFAULT_BAR_TITLE.to_string()
    } else {
        title.to_string()
    }
}

fn active_window(ui: &mut Ui, rect: Rect, along: Along) {
    let active = ui.state.active.clone();
    let t = *ui.t;
    let (a, b) = accents(ui);
    // Just the app's name, reading along the bar in the accent gradient.
    let label = active_label(ui);
    let style = TextStyle::new(t.font.normal).weight(600.0);
    let (text_w, _) = ui.p.measure(&label, style);
    let shown = (text_w + 6.0).min(along.span(rect).1);
    if shown < 20.0 {
        return;
    }
    let line = t.font.normal * 1.5;
    match along {
        Along::Vertical => {
            let (cx, _) = rect.center();
            if let Some(active) = active {
                ui.click(
                    Rect::new(rect.x, rect.center().1 - shown / 2.0, rect.w, shown),
                    Action::FocusWindow(active.hwnd),
                );
            }
            // In the middle of its room (which is the name's own length,
            // or a whole gap at an end of the bar).
            let cy = rect.center().1;
            let text_rect = Rect::new(cx - shown / 2.0, cy - line / 2.0, shown, line);
            ui.p.rotated(90.0, cx, cy, |p| {
                p.text_gradient(&label, text_rect, style, a, b);
            });
        }
        Along::Horizontal => {
            let (_, cy) = rect.center();
            if let Some(active) = active {
                ui.click(
                    Rect::new(rect.center().0 - shown / 2.0, rect.y, shown, rect.h),
                    Action::FocusWindow(active.hwnd),
                );
            }
            let cx = rect.center().0;
            let text_rect = Rect::new(cx - shown / 2.0, cy - line / 2.0, shown, line);
            ui.p.text_gradient(&label, text_rect, style, a, b);
        }
    }
}

fn tray(ui: &mut Ui, rect: Rect) {
    let pal = *ui.pal;
    let t = *ui.t;
    let side = rect.w.min(rect.h) * 0.75;
    ui.icon_button(
        rect.centered(side, side),
        icons::EXPAND_LESS,
        t.icon.medium * 0.9,
        0.0,
        None,
        pal.outline,
        Action::ShowTrayBubble,
    );
}

fn digit_line(t: &crate::tokens::Tokens) -> f32 {
    t.font.large * 1.12
}

fn clock_height(ui: &Ui, fit: Fit) -> f32 {
    let t = ui.t;
    let c = &ui.config.bar.clock;
    let mut h = t.padding.small * 2.0 + digit_line(t) * 2.0 + t.spacing.extra_small;
    if c.show_icon && !fit.no_weekday {
        h += t.font.small * 1.25;
    }
    if c.show_date {
        h += t.font.normal * 1.4;
    }
    if c.show_seconds {
        h += t.font.normal * 1.2;
    }
    h
}

fn clock(ui: &mut Ui, rect: Rect, fit: Fit, along: Along) {
    let t = *ui.t;
    let pal = *ui.pal;
    let (a, b) = accents(ui);
    let c = ui.config.bar.clock.clone();
    let clock = ui.state.clock;
    ui.button(
        rect,
        t.rounding.large,
        pal.on_surface,
        Action::ToggleDashboard,
    );
    let mut pos = along.span(rect).0 + t.padding.small;
    // A piece of the clock, `len` long along the bar.
    let segment = |pos: &mut f32, len: f32| -> Rect {
        let r = match along {
            Along::Vertical => Rect::new(rect.x, *pos, rect.w, len),
            Along::Horizontal => Rect::new(*pos, rect.y, len, rect.h),
        };
        *pos += len;
        r
    };
    // A text piece's length along the bar: its line on a side bar, its
    // measured width (with slack, or the text is ellipsised) on a top or
    // bottom one.
    let fit_len = |measured: f32, line: f32| match along {
        Along::Vertical => line,
        Along::Horizontal => measured.max(line) + 8.0,
    };
    // Weekday, date and seconds only on a side bar: a horizontal one shows
    // the compact hour and minute.
    let stacked = matches!(along, Along::Vertical);
    if stacked && c.show_icon && !fit.no_weekday {
        let h = t.font.small * 1.25;
        let day = crate::state::format_date(clock.year, clock.month, clock.day, "ddd")
            .trim_end_matches('.')
            .to_uppercase();
        let short: String = day.chars().take(3).collect();
        let style = TextStyle::new(t.font.small * 0.85).weight(700.0).center();
        let (tw, _) = ui.p.measure(&short, style);
        ui.p.text(&short, segment(&mut pos, fit_len(tw, h)), style, b);
    }
    if c.show_date {
        let h = t.font.normal * 1.4;
        let date = clock.day.to_string();
        let style = TextStyle::new(t.font.normal).weight(500.0).center();
        let (tw, _) = ui.p.measure(&date, style);
        ui.p.text(
            &date,
            segment(&mut pos, fit_len(tw, h)),
            style,
            pal.on_surface_variant,
        );
    }
    // Big gradient hours over light minutes, with two dots between.
    let line = digit_line(&t);
    let twelve = ui.config.services.use_twelve_hour_clock;
    let size = t.font.large * 1.0;
    let hours = clock.hour_text(twelve);
    let style = TextStyle::new(size).weight(800.0).center();
    let (tw, _) = ui.p.measure(&hours, style);
    ui.p.text_gradient(&hours, segment(&mut pos, fit_len(tw, line)), style, a, b);
    let dots = segment(&mut pos, t.spacing.extra_small);
    let (cx, cy) = rect.center();
    match along {
        Along::Vertical => {
            let dot_y = dots.y + dots.h / 2.0;
            ui.p.circle(cx - 4.0, dot_y, 1.8, a);
            ui.p.circle(cx + 4.0, dot_y, 1.8, b);
        }
        Along::Horizontal => {
            let dot_x = dots.x + dots.w / 2.0;
            ui.p.circle(dot_x, cy - 4.0, 1.8, a);
            ui.p.circle(dot_x, cy + 4.0, 1.8, b);
        }
    }
    let minutes = format!("{:02}", clock.minute);
    let style = TextStyle::new(size).weight(300.0).center();
    let (tw, _) = ui.p.measure(&minutes, style);
    ui.p.text(
        &minutes,
        segment(&mut pos, fit_len(tw, line)),
        style,
        pal.on_surface,
    );
    if c.show_seconds {
        let seconds = format!("{:02}", clock.second);
        let style = TextStyle::new(t.font.normal).center();
        let (tw, _) = ui.p.measure(&seconds, style);
        ui.p.text(
            &seconds,
            segment(&mut pos, fit_len(tw, t.font.normal * 1.2)),
            style,
            pal.on_surface_variant,
        );
    }
}

#[derive(Clone, Copy)]
enum Status {
    Lock,
    Audio,
    Microphone,
    KbLayout,
    Network,
    Bluetooth,
    Battery,
}

fn statuses(ui: &Ui) -> Vec<Status> {
    let osd = &ui.config.osd;
    let force_audio = osd.enabled && osd.enable_mixer && osd.volume_icon_opens_mixer;
    let icons = &ui.config.bar.status_icons;
    let mut shown: Vec<Status> = icons
        .iter()
        .filter(|e| e.enabled || (force_audio && e.id == "audio"))
        .filter_map(|e| {
            Some(match e.id.as_str() {
                "lockStatus" if ui.state.caps_lock || ui.state.num_lock => Status::Lock,
                "audio" => Status::Audio,
                "microphone" => Status::Microphone,
                "kbLayout" if ui.state.keyboard.code().is_some() => Status::KbLayout,
                "network" => Status::Network,
                "bluetooth" if ui.state.bluetooth.is_some() => Status::Bluetooth,
                "battery" if ui.state.battery.is_some() => Status::Battery,
                _ => return None,
            })
        })
        .collect();
    // Belt and suspenders: the icon the volume mixer option needs shows even
    // if the saved list has not caught up. In its place when listed but off,
    // otherwise after the lock indicator (or first).
    if force_audio
        && !icons.iter().any(|e| e.id == "audio")
        && !shown.iter().any(|s| matches!(s, Status::Audio))
    {
        let at = shown
            .iter()
            .position(|s| matches!(s, Status::Lock))
            .map_or(0, |i| i + 1);
        shown.insert(at, Status::Audio);
    }
    shown
}

/// Height of one status row; the battery capsule is taller.
fn status_row(t: &crate::tokens::Tokens, status: Status, along: Along) -> f32 {
    match (status, along) {
        // Standing: the capsule with the percentage under it.
        (Status::Battery, Along::Vertical) => {
            t.icon.small * 1.1 + t.spacing.extra_small + t.font.small * 1.3
        }
        // Lying down: the capsule, its terminal, then the percentage.
        (Status::Battery, Along::Horizontal) => {
            t.icon.small * 1.1 + 3.0 + t.spacing.extra_small * 2.0 + t.font.small * 1.7
        }
        _ => t.icon.small + t.spacing.small,
    }
}

fn status_height(ui: &Ui, along: Along) -> f32 {
    let t = ui.t;
    let shown = statuses(ui);
    // With nothing to show, the group takes no place.
    if shown.is_empty() {
        return 0.0;
    }
    let rows: f32 = shown.iter().map(|&s| status_row(t, s, along)).sum();
    rows.max(t.icon.small) + t.padding.medium * 2.0
}

pub fn network_icon(network: Option<Network>) -> char {
    match network {
        Some(Network::Ethernet) => icons::LAN,
        Some(Network::Wifi { bars, .. }) => match bars {
            0 => icons::SIGNAL_WIFI_0_BAR,
            1 => icons::NETWORK_WIFI_1_BAR,
            2 => icons::NETWORK_WIFI_2_BAR,
            3 => icons::NETWORK_WIFI_3_BAR,
            _ => icons::SIGNAL_WIFI_4_BAR,
        },
        Some(Network::Offline) | None => icons::WIFI_OFF,
    }
}

pub fn volume_icon(percent: f32, muted: bool) -> char {
    if muted {
        icons::VOLUME_OFF
    } else if percent >= 0.5 {
        icons::VOLUME_UP
    } else if percent > 0.0 {
        icons::VOLUME_DOWN
    } else {
        icons::VOLUME_MUTE
    }
}

/// A lightning bolt in a unit square, standing.
const BOLT: [(f32, f32); 6] = [
    (0.62, 0.0),
    (0.08, 0.58),
    (0.46, 0.58),
    (0.38, 1.0),
    (0.92, 0.40),
    (0.54, 0.40),
];

/// The battery as a capsule of liquid: standing on a vertical bar, with the
/// percentage under it; lying down on a horizontal one, with the percentage
/// beside it.
fn battery_capsule(ui: &mut Ui, area: Rect, percent: u8, charging: bool, along: Along) {
    let t = *ui.t;
    let pal = *ui.pal;
    let (a, b) = accents(ui);
    let low = percent <= 15 && !charging;
    let (from, to) = if low { (pal.error, pal.error) } else { (b, a) };
    let long = t.icon.small * 1.1;
    let thick = long * 0.58;
    let standing = along == Along::Vertical;
    let (cx, cy) = area.center();
    let (body, nub) = if standing {
        let body = Rect::new(
            cx - thick / 2.0,
            area.y + t.spacing.extra_small,
            thick,
            long,
        );
        let nub = Rect::new(cx - thick * 0.2, body.y - 2.5, thick * 0.4, 3.0);
        (body, nub)
    } else {
        let body = Rect::new(
            area.x + t.spacing.extra_small,
            cy - thick / 2.0,
            long,
            thick,
        );
        let nub = Rect::new(body.right() - 0.5, cy - thick * 0.2, 3.0, thick * 0.4);
        (body, nub)
    };
    // Terminal nub, shell, then the liquid.
    ui.p.rect(nub, 1.5, pal.outline);
    ui.p.rect(body, thick * 0.3, pal.surface_container_highest);
    let inner = body.inset(2.5);
    let fill = f32::from(percent.min(100)) / 100.0;
    let level = if standing { inner.h } else { inner.w } * fill;
    // The charger just plugged in or out: a few seconds of animation.
    let plug = crate::modules::battery::plug_phase(ui.state, ui.now);
    if let Some((plugged, t)) = plug {
        let fade = (1.0 - t).powf(0.6);
        let colour = if plugged { a } else { pal.outline };
        ui.p.glow(
            body,
            thick * 0.3,
            colour.with_alpha(0.55 * fade),
            6.0 + 4.0 * fade,
        );
    }
    if level > 0.5 {
        // Filling up from the bottom, or from the left.
        let liquid = if standing {
            Rect::new(inner.x, inner.bottom() - level, inner.w, level)
        } else {
            Rect::new(inner.x, inner.y, level, inner.h)
        };
        let radius = (inner.w.min(inner.h) * 0.3).min(level / 2.0);
        ui.p.rect_gradient(liquid, radius, from, to);
        // Plugged in: light runs along the liquid, twice.
        if let Some((true, t)) = plug {
            let run = (t * 2.0).fract();
            let clear = Color::rgba(1.0, 1.0, 1.0, 0.0);
            let light = Color::rgba(1.0, 1.0, 1.0, 0.55 * (1.0 - t));
            ui.p.clip(liquid);
            if standing {
                let band = inner.h * 0.35;
                let top = inner.bottom() - run * (inner.h + band);
                ui.p.rect_vgradient(Rect::new(inner.x, top, inner.w, band), 0.0, clear, light);
            } else {
                let band = inner.w * 0.35;
                let left = inner.x - band + run * (inner.w + band);
                ui.p.rect_gradient(Rect::new(left, inner.y, band, inner.h), 0.0, clear, light);
            }
            ui.p.unclip();
        }
    }
    // The bolt: beats in when plugged in, shrinks away when plugged out.
    let bolt = match plug {
        Some((true, t)) => Some(1.0 + 0.3 * (-((t - 0.08) * 14.0).powi(2)).exp()),
        Some((false, t)) => Some((1.0 - t * 3.0).max(0.0)),
        None => charging.then_some(1.0),
    };
    if let Some(scale) = bolt.filter(|s| *s > 0.01) {
        let (lx, ly) = body.center();
        // A small bolt lying along the battery, inside it, as light or dark
        // as what is under it asks.
        let tall = thick * 1.02 * scale;
        let points = BOLT.map(|(x, y)| {
            let (x, y) = ((x - 0.5) * tall * 0.72, (y - 0.5) * tall * 1.25);
            if standing {
                (lx + x, ly + y)
            } else {
                (lx + y, ly - x)
            }
        });
        // Dark on bright liquid, white on dark; where there is little
        // liquid, as the text.
        let light = 0.2126 * (from.r + to.r) + 0.7152 * (from.g + to.g) + 0.0722 * (from.b + to.b);
        let ink = if fill <= 0.5 {
            pal.on_surface
        } else if light > 0.9 {
            Color::rgba(0.06, 0.06, 0.07, 1.0)
        } else {
            Color::rgba(1.0, 1.0, 1.0, 1.0)
        };
        ui.p.shape(&points, ink, ink, None);
    }
    let label = if standing {
        Rect::new(area.x, body.bottom() + 2.0, area.w, t.font.small * 1.3)
    } else {
        let x = nub.right() + t.spacing.extra_small;
        Rect::new(x, area.y, (area.right() - x).max(0.0), area.h)
    };
    ui.p.text(
        &percent.to_string(),
        label,
        TextStyle::new(t.font.small * 0.85).weight(700.0).center(),
        if low { pal.error } else { pal.on_surface },
    );
}

fn status_icons(ui: &mut Ui, rect: Rect, state: &mut BarState, along: Along) {
    let t = *ui.t;
    let pal = *ui.pal;
    let (a, _) = accents(ui);
    ui.p.rect(rect, t.full, ui.layer);
    let mut pos = along.span(rect).0 + t.padding.medium;
    for status in statuses(ui) {
        let len = status_row(&t, status, along);
        let (cell, cx, cy) = match along {
            Along::Vertical => (
                Rect::new(rect.x, pos, rect.w, len),
                rect.center().0,
                pos + t.icon.small / 2.0,
            ),
            Along::Horizontal => (
                Rect::new(pos, rect.y, len, rect.h),
                pos + t.icon.small / 2.0,
                rect.center().1,
            ),
        };
        match status {
            Status::Lock => {
                ui.p.icon(icons::KEYBOARD_CAPSLOCK, cx, cy, t.icon.small, 1.0, a);
            }
            Status::Audio => {
                let (percent, muted) = ui
                    .state
                    .volume
                    .map_or((0.0, true), |v| (f32::from(v.percent) / 100.0, v.muted));
                ui.p.icon(volume_icon(percent, muted), cx, cy, t.icon.small, 1.0, a);
                let osd = &ui.config.osd;
                // With the mixer and its option on, the icon opens the mixer;
                // otherwise it mutes as always.
                let action = if osd.enabled && osd.enable_mixer && osd.volume_icon_opens_mixer {
                    Action::OpenVolumeMixer
                } else {
                    Action::ToggleMute
                };
                ui.click(cell, action);
            }
            Status::Microphone => {
                ui.p.icon(icons::MIC, cx, cy, t.icon.small, 1.0, a);
                ui.click(cell, Action::OpenSoundSettings);
            }
            Status::KbLayout => {
                let code = ui.state.keyboard.code().unwrap_or_default();
                // Three letters fit the same place as two.
                let size = if code.len() > 2 {
                    t.font.small * 0.95
                } else {
                    t.font.smaller
                };
                let style = TextStyle::new(size).weight(700.0).center();
                ui.p.text(code, cell, style, a);
                // The languages come out beside it.
                state.keyboard = Some(cell);
                ui.click(cell, Action::ToggleKeyboard);
            }
            Status::Network => {
                let online = !matches!(ui.state.network, Some(Network::Offline) | None);
                let colour = if online { a } else { pal.outline };
                let icon = network_icon(ui.state.network);
                ui.p.icon(icon, cx, cy, t.icon.small, 1.0, colour);
                // The Wi-Fi panel comes out beside it.
                state.network = Some(cell);
                ui.click(cell, Action::ToggleWifi);
            }
            Status::Bluetooth => {
                let (icon, colour) = if ui.state.bluetooth == Some(true) {
                    (icons::BLUETOOTH, a)
                } else {
                    (icons::BLUETOOTH_DISABLED, pal.outline)
                };
                ui.p.icon(icon, cx, cy, t.icon.small, 1.0, colour);
                // The Bluetooth panel comes out beside it.
                state.bluetooth = Some(cell);
                ui.click(cell, Action::ToggleBluetooth);
            }
            Status::Battery => {
                if let Some(battery) = ui.state.battery {
                    battery_capsule(ui, cell, battery.percent, battery.charging, along);
                    state.battery = Some(cell);
                    ui.click(cell, Action::ToggleBattery);
                }
            }
        }
        pos += len;
    }
}

/// The user's picture in a gradient ring, brighter under the pointer.
pub fn avatar(
    ui: &mut Ui,
    shape: Rect,
    picture: &norbanner_shell::icons::IconImage,
    (a, b): (Color, Color),
    hovered: bool,
) {
    let side = shape.w;
    ui.p.glow(
        shape,
        side / 2.0,
        a.with_alpha(if hovered { 0.75 } else { 0.2 }),
        if hovered { 12.0 } else { 5.0 },
    );
    ui.p.rect_gradient(shape, side / 2.0, a, b);
    let inner = shape.inset((side * 0.07).max(2.0));
    ui.p.image(
        crate::state::image_key("avatar"),
        picture,
        inner,
        inner.w / 2.0,
    );
}

/// The power button: the user's picture in a ring, or, without
/// one, a dark well with the power symbol drawn in. The pointer over it
/// opens the control centre beside it; a click keeps it open.
pub fn power_button(ui: &mut Ui, rect: Rect) {
    let pal = *ui.pal;
    let (a, b) = accents(ui);
    let hovered = ui.hovered(rect);
    ui.click(rect, Action::ToggleSession);
    let side = rect.w.min(rect.h) * 0.9;
    let shape = rect.centered(side, side);
    let (cx, cy) = shape.center();
    if let Some(picture) = ui.state.avatar.clone() {
        avatar(ui, shape, &picture, (a, b), hovered);
        return;
    }
    // A gradient ring around a dark well; under the pointer the well turns
    // to the error colour, warning that this ends the session.
    let (inner, ink, ink2) = if hovered {
        ui.p.glow(shape, side / 2.0, pal.error, 10.0);
        (pal.error_container, pal.error, pal.error)
    } else {
        (pal.surface_container_high, a, b)
    };
    ui.p.rect_gradient(shape, side / 2.0, a, b);
    ui.p.circle(cx, cy, side / 2.0 - 2.5, inner);
    // The power symbol, drawn: an open ring and a stem through its gap.
    let r = side * 0.24;
    let stroke = (side * 0.075).max(2.0);
    let gap = 0.75;
    ui.p.arc(
        cx,
        cy,
        r,
        gap,
        std::f32::consts::TAU - gap * 2.0,
        stroke,
        ink,
    );
    ui.p.rect(
        Rect::new(cx - stroke / 2.0, cy - r * 1.3, stroke, r * 1.1),
        stroke / 2.0,
        ink2,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_label_uses_the_configured_title() {
        assert_eq!(desktop_label("My PC"), "My PC");
        assert_eq!(desktop_label("  Mi escritorio  "), "Mi escritorio");
        // Blank leaves the bar with Norbanner's own name, never empty.
        assert_eq!(desktop_label(""), norbanner_config::DEFAULT_BAR_TITLE);
        assert_eq!(desktop_label("   "), norbanner_config::DEFAULT_BAR_TITLE);
    }

    #[test]
    fn many_windows_fit_the_badge() {
        assert_eq!(count_label(2), "2");
        assert_eq!(count_label(9), "9");
        assert_eq!(count_label(23), "9+");
    }

    #[test]
    fn the_axis_follows_the_bar_shape() {
        let tall = Rect::new(0.0, 0.0, 40.0, 800.0);
        let wide = Rect::new(0.0, 0.0, 800.0, 40.0);
        assert!(matches!(Along::of(tall), Along::Vertical));
        assert!(matches!(Along::of(wide), Along::Horizontal));
        assert_eq!(Along::Vertical.span(tall), (0.0, 800.0));
        assert_eq!(Along::Horizontal.span(wide), (0.0, 800.0));
    }

    #[test]
    fn fit_levels_keep_weather_and_reduce_optional_content() {
        let levels = Fit::levels(3);
        assert_eq!(levels.len(), 6);
        assert_eq!(
            (levels[0].max_tiles, levels[0].no_weekday, levels[0].no_tray),
            (3, false, false)
        );
        assert_eq!(
            (levels[1].max_tiles, levels[1].no_weekday, levels[1].no_tray),
            (3, true, false)
        );
        assert_eq!(
            (levels[2].max_tiles, levels[2].no_weekday, levels[2].no_tray),
            (3, true, true)
        );
        assert_eq!(
            levels
                .iter()
                .skip(3)
                .map(|fit| fit.max_tiles)
                .collect::<Vec<_>>(),
            vec![2, 1, 0]
        );
    }
}
