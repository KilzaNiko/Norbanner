//! The app's side of the desktop: one layer per screen, drawn only when
//! something on it changed and windows do not cover it; editing (drag,
//! resize, restyle, add, remove) and writing notes.

use std::{sync::Arc, thread, time::Instant};

use norbanner_config::{WIDGET_PARTS, WIDGET_STYLES, Widget, widget_min_size, widget_size};
use norbanner_core::geom::Rect;
use norbanner_shell::desktop_items::{self, DesktopItem};
use windows::Win32::{
    Foundation::POINT,
    UI::{
        Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_BACK, VK_ESCAPE, VK_RETURN, VK_V},
        WindowsAndMessaging::{GetCursorPos, SetForegroundWindow},
    },
};

use super::{App, Work, wake};

use crate::{
    actions::{Action, Desk},
    desktop::{DesktopLayer, Drag, Grab},
    menu::Entry,
    modules::widgets::{self, DeskIcon, DeskView, GRID},
    screen::BarDrop,
    strings::{self, word},
    tokens::Tokens,
    ui::{HitKind, Ui},
};

/// Balances a successful COM apartment initialization on this worker thread.
struct ComApartment;

impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: This guard is created only after CoInitializeEx succeeds.
        unsafe {
            windows::Win32::System::Com::CoUninitialize();
        }
    }
}

const COLORS: [&str; 3] = ["primary", "secondary", "tertiary"];
const BACKGROUNDS: [&str; 4] = ["glass", "liquid", "solid", "none"];
/// Icons of the widget kinds, in `widgets::KINDS` order.
const WIDGET_GLYPHS: [char; widgets::KINDS.len()] = [
    crate::icons::SCHEDULE,
    crate::icons::MUSIC_NOTE,
    crate::icons::CHAT,
    crate::icons::APPS,
    crate::icons::CONTENT_PASTE,
    crate::icons::MEMORY,
    crate::icons::TERMINAL,
    crate::icons::GRAPHIC_EQ,
];

/// Vertical tilt presets of the widget menu: degrees and their words.
const PITCHES: [(f32, &str); 5] = [
    (0.0, "tilt_none"),
    (12.0, "tilt_top"),
    (22.0, "tilt_top_strong"),
    (-12.0, "tilt_bottom"),
    (-22.0, "tilt_bottom_strong"),
];

/// Tilt presets of the widget menu: degrees and their words.
const TILTS: [(f32, &str); 5] = [
    (0.0, "tilt_none"),
    (14.0, "tilt_left"),
    (26.0, "tilt_left_strong"),
    (-14.0, "tilt_right"),
    (-26.0, "tilt_right_strong"),
];

impl App {
    /// Creates, moves or removes desktop layers to match the screens (none
    /// while the desktop is turned off).
    pub(super) fn sync_desks(&mut self) {
        if !self.config.desktop.enabled {
            crate::desktop::hide_windows_icons(false);
            self.desks.clear();
            self.desk_editing = false;
            self.desk_note = None;
            return;
        }
        let screens: Vec<(isize, windows::Win32::Foundation::RECT, f32)> = self
            .screens
            .iter()
            .map(|s| (s.monitor, s.rect, s.scale))
            .collect();
        self.desks
            .retain(|d| screens.iter().any(|(m, _, _)| *m == d.monitor));
        for (monitor, rect, scale) in screens {
            if let Some(desk) = self.desks.iter_mut().find(|d| d.monitor == monitor) {
                if (desk.rect != rect || (desk.scale - scale).abs() > f32::EPSILON)
                    && let Err(error) = desk.relocate(&self.gpu, rect, scale)
                {
                    norbanner_shell::log::line(&format!("desktop: {error:#}"));
                }
            } else {
                match DesktopLayer::new(&self.gpu, monitor, rect, scale) {
                    Ok(desk) => self.desks.push(desk),
                    Err(error) => {
                        norbanner_shell::log::line(&format!("desktop: {error:#}"));
                    }
                }
            }
        }
        self.keep_desks_low();
        self.follow_screen_layout();
        for desk in &mut self.desks {
            desk.check_covered();
            desk.dirty = true;
        }
        if self.state.wallpaper.is_none() {
            self.load_backdrop(self.wallpaper_generation);
        }
        // Norbanner's icons in place of Windows' ones, never both.
        crate::desktop::hide_windows_icons(!self.desks.is_empty() && self.config.desktop.icons);
        self.request_desk_items();
    }

    /// The logical sizes of the desktop's screens, main first.
    fn screen_sizes(&self) -> Vec<(f32, f32)> {
        let mut sizes: Vec<(u32, (f32, f32))> = (0..self.desks.len())
            .map(|i| (self.desk_number(i), self.desks[i].logical_size()))
            .collect();
        sizes.sort_by_key(|(number, _)| *number);
        sizes.into_iter().map(|(_, size)| size).collect()
    }

    /// Each arrangement of screens keeps its own widgets. When it changes
    /// (a monitor plugged in or out, another resolution), the current
    /// widgets stay with the old one and the new one's come back; the first
    /// time, the current ones fitted to the new screens.
    fn follow_screen_layout(&mut self) {
        let sizes = self.screen_sizes();
        if sizes.is_empty() {
            return;
        }
        let key = widgets::screens_key(&sizes);
        let old = self.config.desktop.layout_key.clone();
        if old == key {
            return;
        }
        let current = self.config.desktop.widgets.clone();
        let next = if old.is_empty() {
            // The first time: these widgets are this arrangement's; only
            // ones on a screen that is not here move.
            if current.iter().any(|w| w.screen as usize >= sizes.len()) {
                widgets::fit_layout(&current, &sizes, &sizes)
            } else {
                current.clone()
            }
        } else if let Some(saved) = self.config.desktop.layouts.get(&key) {
            saved.clone()
        } else {
            let from = widgets::key_sizes(&old);
            widgets::fit_layout(&current, &from, &sizes)
        };
        self.desk_focus = None;
        self.save_config(move |c| {
            if !old.is_empty() {
                c.desktop.layouts.insert(old, current);
            }
            c.desktop.widgets = next;
            c.desktop.layout_key = key;
        });
        self.mark_desks_dirty();
    }

    /// Copies this arrangement's widgets, fitted, to every other one saved.
    fn sync_layouts(&mut self) {
        let key = self.config.desktop.layout_key.clone();
        let from = widgets::key_sizes(&key);
        let current = self.config.desktop.widgets.clone();
        let others: Vec<String> = self
            .config
            .desktop
            .layouts
            .keys()
            .filter(|k| **k != key)
            .cloned()
            .collect();
        self.save_config(move |c| {
            for other in others {
                let to = widgets::key_sizes(&other);
                c.desktop
                    .layouts
                    .insert(other, widgets::fit_layout(&current, &from, &to));
            }
        });
    }

    /// Lists the Desktop folder off the UI thread (and, the first time,
    /// where Windows' desktop shows each item).
    pub(super) fn request_desk_items(&mut self) {
        if self.desks.is_empty() || !self.config.desktop.icons {
            return;
        }
        self.desk_items_stamp = desktop_items::stamp();
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let first = self.config.desktop.icon_cells.is_empty();
        let _ = thread::Builder::new()
            .name("desktop-items".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _com = unsafe {
                    windows::Win32::System::Com::CoInitializeEx(
                        None,
                        windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                    )
                }
                .ok()
                .map(|()| ComApartment);
                let items = desktop_items::list();
                let layout = if first {
                    desktop_items::windows_layout()
                } else {
                    Vec::new()
                };
                let _ = tx.send(Work::DeskItems(items, layout));
                wake(control);
            });
    }

    /// The Desktop folder's items arrived: places new ones, the first time
    /// where Windows' desktop had them.
    pub(super) fn desk_items_arrived(
        &mut self,
        items: Vec<DesktopItem>,
        layout: &[(String, i32, i32)],
    ) {
        if !layout.is_empty()
            && self.config.desktop.icon_cells.is_empty()
            && let Some(main) = (0..self.desks.len()).find(|&i| self.desk_number(i) == 0)
        {
            {
                let desk = &self.desks[main];
                let work = desk.work_area();
                let s = desk.scale;
                let cell = widgets::icon_cell(self.config.desktop.icon_size_px());
                for (id, x, y) in layout {
                    let lx = *x as f32 / s - work.x;
                    let ly = *y as f32 / s - work.y;
                    let col = (lx / cell.0).round().max(0.0) as u32;
                    let row = (ly / cell.1).round().max(0.0) as u32;
                    self.config
                        .desktop
                        .icon_cells
                        .entry(id.to_lowercase())
                        .or_insert([col, row]);
                }
                self.save_icon_cells();
            }
        }
        for item in &items {
            let _ = self.state.icons.get(&item.id);
        }
        self.desk_items = items;
        self.mark_desks_dirty();
    }

    /// Which cells of the main screen's icon grid widgets cover.
    /// A screen's whole area, and the part of it widgets can use (without
    /// the bar and the frame).
    pub(super) fn widget_space(&self, desk: &DesktopLayer) -> (Rect, Rect) {
        let bounds = desk.bounds();
        let tokens = Tokens::for_scale(&self.config, desk.scale);
        let safe = widgets::safe_area_with_bar(
            &self.config,
            &tokens,
            bounds,
            self.screen_shows_bar(desk.monitor),
        );
        (bounds, safe)
    }

    /// Where desktop icons go: Windows' work area, but never under the bar
    /// or the frame even when Windows has just dropped the reservation.
    pub(super) fn icon_area(&self, desk: &DesktopLayer) -> Rect {
        let work = desk.work_area();
        let (_, safe) = self.widget_space(desk);
        let left = work.x.max(safe.x);
        let top = work.y.max(safe.y);
        let right = work.right().min(safe.right()).max(left + 1.0);
        let bottom = work.bottom().min(safe.bottom()).max(top + 1.0);
        Rect::new(left, top, right - left, bottom - top)
    }

    pub(super) fn widget_cells(
        &self,
        desk: &DesktopLayer,
        work: Rect,
        cols: u32,
        rows: u32,
    ) -> Vec<bool> {
        let (bounds, safe) = self.widget_space(desk);
        let rects: Vec<Rect> = self
            .config
            .desktop
            .widgets
            .iter()
            .filter(|w| w.screen == 0)
            .map(|w| widgets::rect_of(w, bounds, safe))
            .collect();
        widgets::blocked_cells(
            (work.x, work.y),
            cols,
            rows,
            &rects,
            widgets::icon_cell(self.config.desktop.icon_size_px()),
        )
    }

    pub(super) fn save_icon_cells(&mut self) {
        let cells = self.config.desktop.icon_cells.clone();
        self.save_config(|c| c.desktop.icon_cells = cells);
    }

    /// Reads Claude Code's logs on a worker (only what is new since the
    /// last time) and sends the totals back.
    pub(super) fn request_claude(&self) {
        use std::sync::atomic::Ordering;
        if self.claude_busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let tracker = Arc::clone(&self.claude);
        let busy = Arc::clone(&self.claude_busy);
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let spawned = thread::Builder::new()
            .name("claude-usage".into())
            .spawn(move || {
                let usage = tracker.lock().ok().map(|mut tracker| {
                    tracker.refresh(
                        std::time::SystemTime::now(),
                        norbanner_shell::claude_usage::local_offset(),
                    )
                });
                busy.store(false, Ordering::Release);
                if let Some(usage) = usage {
                    let _ = tx.send(Work::Claude(usage));
                    wake(control);
                }
            });
        if spawned.is_err() {
            self.claude_busy.store(false, Ordering::Release);
        }
    }

    /// Keeps the wash of colour of the playing song's cover up to date.
    pub(super) fn update_ambient(&mut self) {
        let art = self.state.media.as_ref().and_then(|t| t.artwork.clone());
        let id = art.as_ref().map_or(0, |a| Arc::as_ptr(a) as usize);
        if self.state.ambient.as_ref().map(|(k, _)| *k) == Some(id)
            || (id == 0 && self.state.ambient.is_none())
        {
            return;
        }
        self.state.ambient = art.map(|art| (id, Arc::new(crate::backdrop::ambient(&art))));
        self.state.cover_color = self
            .state
            .ambient
            .as_ref()
            .and_then(|(_, wash)| crate::backdrop::cover_color(wash));
        self.mark_desks_dirty();
    }

    /// Whether something on a shown layer moves on its own now: a music
    /// widget while a song plays, or a hover or drop effect fading.
    fn desk_moving(&self, now: Instant) -> bool {
        let shown = self.desks.iter().any(|d| !d.covered || d.raised());
        if !shown {
            return false;
        }
        self.desk_music_moves() || self.desk_moving_else(now)
    }

    /// Whether something on the desktop moves besides its music widgets.
    fn desk_moving_else(&self, now: Instant) -> bool {
        self.live
            .as_ref()
            .is_some_and(crate::live_wallpaper::Live::moving)
            || self.desk_effects(now)
    }

    /// Whether anything but the animated wallpaper moves.
    fn desk_moves_besides_live(&self, now: Instant) -> bool {
        self.desk_effects(now) || self.desk_music_moves()
    }

    /// Whether a music widget moves: one that does, while a song plays.
    fn desk_music_moves(&self) -> bool {
        self.state.media.as_ref().is_some_and(|t| t.playing)
            && self
                .config
                .desktop
                .widgets
                .iter()
                .any(widgets::moves_with_music)
    }

    /// Hovers and drops fading, items dragged, a wallpaper fading in.
    fn desk_effects(&self, now: Instant) -> bool {
        let fading = self
            .desk_hover
            .as_ref()
            .is_some_and(|(_, since)| now.duration_since(*since) < widgets::HOVER_TIME)
            || self
                .desk_hover_left
                .as_ref()
                .is_some_and(|(_, since)| now.duration_since(*since) < widgets::HOVER_TIME);
        let dragging = self.desk_icon_drag.as_ref().is_some_and(|d| d.moved)
            || self.desk_fence_drag.as_ref().is_some_and(|d| d.moved);
        // A flip clock turning its cards.
        let flipping = self
            .config
            .desktop
            .widgets
            .iter()
            .any(|w| w.kind == "clock" && crate::modules::clocks::flipping(w));
        let wallpaper = self.state.wallpaper_before.is_some();
        // The drip card, while its shaders are made.
        let liquid = crate::render::gel::awaited();
        fading || dragging || flipping || wallpaper || liquid
    }

    /// Moves the drip widgets' liquid on while a song plays.
    pub(super) fn drip_tick(&mut self, now: Instant) {
        let dt = self.drip_last.map_or(0.0, |last| {
            now.saturating_duration_since(last).as_secs_f32()
        });
        self.drip_last = Some(now);
        if self.state.media.as_ref().is_some_and(|t| t.playing) {
            self.state.drip.clock += dt.min(0.25);
        }
    }

    /// Starts or stops the desktop's animation timer (about 30 frames a
    /// second, only while something moves).
    pub(super) fn keep_desk_animating(&mut self, now: Instant) {
        let want = self.desk_moving(now);
        // Beautiful lyrics glide at 60 frames a second as a line starts;
        // the rest needs 30.
        let playing = self.state.media.as_ref().is_some_and(|t| t.playing);
        let smooth = playing
            && crate::modules::lyric_fx::gliding(&self.state)
            && self
                .config
                .desktop
                .widgets
                .iter()
                .any(|w| w.kind == "lyrics" && w.style == "beautiful");
        // A video wallpaper plays as smoothly as the screen allows.
        let video = self
            .live
            .as_ref()
            .is_some_and(|l| matches!(l, crate::live_wallpaper::Live::Video(_)) && l.moving());
        let every = if video {
            16
        } else {
            self.config.appearance.frame_ms(smooth)
        };
        // Fewer frames while the shell uses too much.
        let every = crate::pace::frame(every);
        if want == self.desk_anim && (!want || every == self.desk_anim_ms) {
            return;
        }
        self.desk_anim = want;
        self.desk_anim_ms = every;
        // SAFETY: Starts, retimes or stops a timer on our own window.
        unsafe {
            if want {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(
                    Some(self.control),
                    super::TIMER_DESK_ANIM,
                    every,
                    None,
                );
            } else {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                    Some(self.control),
                    super::TIMER_DESK_ANIM,
                );
            }
        }
    }

    /// A frame of the desktop's animation: redraw the layers that show.
    pub(super) fn desk_anim_tick(&mut self) {
        let now = Instant::now();
        if self
            .state
            .wallpaper_before
            .as_ref()
            .is_some_and(|(_, _, since)| since.elapsed() >= widgets::WALLPAPER_FADE)
        {
            self.drop_old_wallpaper();
        }
        // The timer runs faster than a video or a GIF has frames: without a
        // new one, and with nothing else moving, there is nothing to draw.
        if self.live.is_some() && !self.advance_live(now) && !self.desk_moves_besides_live(now) {
            return;
        }
        for desk in &mut self.desks {
            if !desk.covered || desk.raised() {
                desk.tick = true;
            }
        }
    }

    /// Whether a widget on the desktop shows what is playing.
    pub(super) fn desk_shows_media(&self) -> bool {
        !self.desks.is_empty()
            && self
                .config
                .desktop
                .widgets
                .iter()
                .any(|w| w.kind == "music" || w.kind == "lyrics")
    }

    /// Whether a widget on the desktop shows lyrics.
    pub(super) fn desk_wants_lyrics(&self) -> bool {
        !self.desks.is_empty()
            && self
                .config
                .desktop
                .widgets
                .iter()
                .any(|w| w.kind == "lyrics" || (w.kind == "music" && w.shows("lyrics")))
    }

    fn desk_ids(&self) -> Vec<isize> {
        self.desks.iter().map(DesktopLayer::id).collect()
    }

    /// Puts each layer back right in front of Windows' desktop.
    pub(super) fn keep_desks_low(&self) {
        let ids = self.desk_ids();
        for desk in &self.desks {
            desk.keep_low(&ids);
        }
    }

    /// Which screen number (0 = main, then left to right) a layer shows,
    /// the number widgets are stored with.
    pub(super) fn desk_number(&self, index: usize) -> u32 {
        let main = |d: &DesktopLayer| {
            d.rect.left <= 0 && d.rect.top <= 0 && d.rect.right > 0 && d.rect.bottom > 0
        };
        let mut order: Vec<usize> = (0..self.desks.len()).collect();
        order.sort_by_key(|&i| {
            (
                !main(&self.desks[i]),
                self.desks[i].rect.left,
                self.desks[i].rect.top,
            )
        });
        order.iter().position(|&i| i == index).unwrap_or(0) as u32
    }

    pub(super) fn desk_index(&self, hwnd: isize) -> Option<usize> {
        self.desks.iter().position(|d| d.id() == hwnd)
    }

    pub(super) fn mark_desks_dirty(&mut self) {
        for desk in &mut self.desks {
            desk.dirty = true;
        }
    }

    /// Whether a layer has something to draw now.
    /// Tells each layer where panels of clear glass are over it.
    pub(super) fn follow_panels(&mut self) {
        for desk in &mut self.desks {
            let under = self
                .screens
                .iter()
                .find(|screen| screen.monitor == desk.monitor)
                .map(crate::screen::Screen::see_through)
                .unwrap_or_default();
            if desk.under_glass != under {
                desk.under_glass = under;
                desk.dirty = true;
            }
        }
    }

    pub(super) fn desk_wants_frame(&self) -> bool {
        self.desks
            .iter()
            .any(|d| (d.dirty || d.tick) && (!d.covered || d.raised()))
    }

    /// Drops the wallpaper's cut out subject, its copy on the card too.
    pub(super) fn forget_subject(&mut self) {
        if let Some((number, _)) = self.state.subject.take() {
            crate::render::paint::forget_image(crate::modules::clocks::subject_key(number));
        }
    }

    /// Looks for what stands out in the wallpaper while a depth clock is on
    /// the desktop, once for each wallpaper, on a worker.
    fn keep_subject(&mut self) {
        let wanted = self.config.desktop.widgets.iter().any(Widget::in_depth)
            && crate::ui::still_wallpaper(&self.config, &self.state);
        if !wanted {
            if self.state.subject.is_some() {
                self.forget_subject();
                self.mark_desks_dirty();
            }
            return;
        }
        let Some((number, image)) = self.state.wallpaper.clone() else {
            return;
        };
        if self.subject_wanted.is_some()
            || self.state.subject.as_ref().map(|(n, _)| *n) == Some(number)
        {
            return;
        }
        self.subject_wanted = Some(number);
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let started = std::thread::Builder::new()
            .name("wallpaper-subject".into())
            .spawn(move || {
                // SAFETY: COM and the priority of this worker thread only.
                unsafe {
                    use windows::Win32::System::{
                        Com::{COINIT_MULTITHREADED, CoInitializeEx},
                        Threading::{
                            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                        },
                    };
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                let subject = norbanner_shell::subject::Subject::find(&image);
                let _ = tx.send(super::Work::Subject(number, subject));
                super::wake(control);
            });
        if started.is_err() {
            self.subject_wanted = None;
        }
    }

    /// Once a second: what changes with time redraws, the load is sampled
    /// for a system widget, and layers learn whether windows cover them.
    pub(super) fn desk_second(&mut self, clock_minute_changed: bool) {
        if self.desks.is_empty() {
            return;
        }
        // Explorer, restarted, shows its icons again.
        crate::desktop::hide_windows_icons(self.config.desktop.icons);
        for desk in &mut self.desks {
            desk.check_covered();
        }
        // Covered, the fade had no frames to end in.
        if self
            .state
            .wallpaper_before
            .as_ref()
            .is_some_and(|(_, _, since)| since.elapsed() > widgets::WALLPAPER_FADE * 2)
        {
            self.drop_old_wallpaper();
        }
        self.sync_live();
        self.keep_subject();
        if self.config.desktop.icons && desktop_items::stamp() != self.desk_items_stamp {
            self.request_desk_items();
        }
        // Claude Code's tokens: every half minute while a widget shows them.
        let claude_shown = self
            .config
            .desktop
            .widgets
            .iter()
            .any(|w| w.kind == "claude")
            && self.desks.iter().any(|d| !d.covered || d.raised());
        if claude_shown
            && (self.state.claude.is_none() || self.state.clock.second.is_multiple_of(30))
        {
            self.request_claude();
        }
        let playing = self.state.media.as_ref().is_some_and(|t| t.playing);
        let numbers: Vec<u32> = (0..self.desks.len()).map(|i| self.desk_number(i)).collect();
        let mut sample = false;
        for (i, desk) in self.desks.iter_mut().enumerate() {
            if desk.covered && !desk.raised() {
                continue;
            }
            let shown = self
                .config
                .desktop
                .widgets
                .iter()
                .filter(|w| w.screen == numbers[i]);
            let mut needs = false;
            for widget in shown {
                needs |= match widget.kind.as_str() {
                    "clock" => widget.shows("seconds") || clock_minute_changed,
                    "music" => playing,
                    "calendar" => clock_minute_changed,
                    "system" => {
                        sample = true;
                        true
                    }
                    _ => false,
                };
            }
            desk.dirty |= needs;
        }
        if sample {
            self.state.usage = self.sampler.sample();
        }
    }

    /// Draws the layers that changed and show.
    pub(super) fn draw_desks(&mut self, now: Instant) {
        let view = DeskView {
            editing: self.desk_editing,
            note: self.desk_note,
            screen: 0,
            caret: true,
            focus: self.desk_focus,
            panel_scroll: self.desk_panel_scroll,
            list: self.desk_list,
            list_scroll: self.desk_list_scroll,
            no_bar: false,
        };
        let numbers: Vec<u32> = (0..self.desks.len()).map(|i| self.desk_number(i)).collect();
        let no_bars: Vec<bool> = self
            .desks
            .iter()
            .map(|desk| !self.screen_shows_bar(desk.monitor))
            .collect();
        let palette = self.theme.palette;
        let other = self.theme_other.palette;
        let dark = self.theme.dark;
        // Only the layers drawn now need their items laid out (this runs on
        // every frame of anything, the bar's included).
        let drawn: Vec<bool> = self
            .desks
            .iter()
            .map(|desk| (desk.dirty || desk.tick) && (!desk.covered || desk.raised()))
            .collect();
        if !drawn.contains(&true) {
            return;
        }
        // Where only widgets that follow the music move, only they are
        // drawn again.
        let alone = !self.desk_editing
            && self.live.is_none()
            && self.desk_note.is_none()
            && self.desk_band.is_none()
            && !self.desk_moving_else(now);
        let mut drawn = drawn;
        for (i, whole) in drawn.iter_mut().enumerate() {
            *whole = *whole && !self.draw_moving_widgets(i, alone, now);
        }
        if !drawn.contains(&true) {
            return;
        }
        let icon_sets: Vec<(Vec<DeskIcon>, Vec<widgets::Fence>)> = self
            .desks
            .iter()
            .enumerate()
            .map(|(i, desk)| {
                if drawn[i] && numbers[i] == 0 {
                    self.icon_layout(desk)
                } else {
                    (Vec::new(), Vec::new())
                }
            })
            .collect();
        let bands: Vec<Option<Rect>> = (0..self.desks.len())
            .map(|i| if drawn[i] { self.band_on(i) } else { None })
            .collect();
        let places: Vec<_> = (0..self.desks.len())
            .map(|i| {
                if drawn[i] {
                    self.drop_places(i)
                } else {
                    (Vec::new(), Vec::new(), None, 0.0)
                }
            })
            .collect();
        let fade = |since: &Instant| {
            (now.duration_since(*since).as_secs_f32() / widgets::HOVER_TIME.as_secs_f32())
                .clamp(0.0, 1.0)
        };
        let hover = self
            .desk_hover
            .as_ref()
            .map(|(id, since)| (id.clone(), fade(since)));
        let hover_left = self
            .desk_hover_left
            .as_ref()
            .map(|(id, since)| (id.clone(), 1.0 - fade(since)));
        let dragged_icon = self.desk_icon_drag.clone().filter(|d| d.moved);
        let live = self.live.as_ref();
        for (i, desk) in self.desks.iter_mut().enumerate() {
            if !drawn[i] {
                continue;
            }
            let (icons, fences) = &icon_sets[i];
            let band = bands[i];
            // Dragged items follow the pointer together.
            let dragged = dragged_icon.as_ref().and_then(|drag| {
                let (px, py) = desk.pointer?;
                let moving: Vec<usize> = icons
                    .iter()
                    .enumerate()
                    .filter(|(_, icon)| drag.ids.contains(&icon.id))
                    .map(|(n, _)| n)
                    .collect();
                Some((moving, (px - drag.from.0, py - drag.from.1)))
            });
            desk.dirty = false;
            desk.tick = false;
            let tokens = Tokens::for_scale(&self.config, desk.scale);
            let bounds = desk.bounds();
            let pointer = desk.pointer;
            let pressed = desk.pressed.is_some() || desk.drag.is_some();
            let scale = desk.scale;
            let under_glass = if desk.raised() {
                Vec::new()
            } else {
                desk.under_glass.clone()
            };
            let mut hits = Vec::new();
            let mut placed = Vec::new();
            let config = &self.config;
            let state = &self.state;
            let view = DeskView {
                screen: numbers[i],
                no_bar: no_bars[i],
                ..view
            };
            let mut glass = crate::ui::glass(config, &palette);
            if let Some((look, _)) = &mut glass
                && crate::ui::still_wallpaper(config, state)
            {
                let surface = desk.surface();
                let (w, h) = (surface.width, surface.height);
                look.wallpaper = self.gpu.wallpaper_picture(&state.wallpaper, w, h);
            }
            let drawn = self.gpu.frame_clear(desk.surface(), 96.0 * scale, |p| {
                p.glass = glass;
                // The animated wallpaper first, under everything.
                if let Some(live) = live {
                    live.paint(p, bounds);
                }
                let mut ui = Ui {
                    p,
                    pal: &palette,
                    t: &tokens,
                    config,
                    state,
                    hits: &mut hits,
                    pointer,
                    pressed,
                    now,
                    layer: palette.surface_container,
                };
                placed = widgets::draw(
                    &mut ui,
                    bounds,
                    &config.desktop.widgets,
                    view,
                    widgets::DeskExtras {
                        icons,
                        fences,
                        band,
                        dragged,
                        hover: hover.clone(),
                        hover_left: hover_left.clone(),
                        slots: &places[i].0,
                        targets: &places[i].1,
                        drop_fence: places[i].2.as_deref(),
                        drop_fade: places[i].3,
                        palettes: (palette, other, dark),
                    },
                );
                // Under a panel's clear glass, the wallpaper alone.
                for &part in &under_glass {
                    ui.p.wipe(part);
                    ui.p.clip(part);
                    if let Some(live) = live {
                        live.paint(ui.p, bounds);
                    } else if config.desktop.wallpaper && !state.engine {
                        widgets::wallpaper(&mut ui, bounds);
                    }
                    ui.p.unclip();
                }
            });
            desk.icons = icons
                .iter()
                .map(|icon| (icon.id.clone(), icon.rect))
                .collect();
            desk.fences = fences
                .iter()
                .map(|fence| (fence.key.to_string(), fence.rect))
                .collect();
            if let Err(error) = drawn {
                norbanner_shell::log::line(&format!("could not draw the desktop: {error:#}"));
            }
            desk.hits = hits;
            desk.placed = placed;
        }
    }

    /// Draws again only the widgets of a layer that move with the music.
    /// `false` when the whole layer has to be drawn: something else changed
    /// (or moves, when they are not `alone`), or another item sits too
    /// close to one of them.
    fn draw_moving_widgets(&mut self, i: usize, alone: bool, now: Instant) -> bool {
        let no_bar = !self.screen_shows_bar(self.desks[i].monitor);
        let config = &self.config;
        let state = &self.state;
        let palettes = (
            self.theme.palette,
            self.theme_other.palette,
            self.theme.dark,
        );
        let desk = &mut self.desks[i];
        let bounds = desk.bounds();
        let scale = desk.scale;
        let moving = if alone && desk.drag.is_none() && desk.under_glass.is_empty() {
            let around: Vec<Rect> = desk
                .icons
                .iter()
                .chain(&desk.fences)
                .map(|(_, r)| *r)
                .collect();
            widgets::moving(&config.desktop.widgets, &desk.placed, &around, bounds)
        } else {
            Vec::new()
        };
        let parts: Vec<windows::Win32::Foundation::RECT> = moving
            .iter()
            .map(|(_, _, reach)| widgets::pixels(*reach, scale))
            .collect();
        let fresh = desk.dirty;
        if !desk.surface().in_parts(fresh, &parts) {
            return false;
        }
        desk.tick = false;
        let tokens = Tokens::for_scale(config, scale);
        let mut glass = crate::ui::glass(config, &palettes.0);
        if let Some((look, _)) = &mut glass
            && crate::ui::still_wallpaper(config, state)
        {
            let surface = desk.surface();
            let (w, h) = (surface.width, surface.height);
            look.wallpaper = self.gpu.wallpaper_picture(&state.wallpaper, w, h);
        }
        let pointer = desk.pointer;
        // What can be pressed on them does not move: the last whole frame's
        // regions stay.
        let mut hits = Vec::new();
        let drawn = self
            .gpu
            .frame_parts(desk.surface(), 96.0 * scale, &parts, |p| {
                p.glass = glass;
                let mut ui = Ui {
                    p,
                    pal: &palettes.0,
                    t: &tokens,
                    config,
                    state,
                    hits: &mut hits,
                    pointer,
                    pressed: false,
                    now,
                    layer: palettes.0.surface_container,
                };
                let view = DeskView {
                    no_bar,
                    ..DeskView::default()
                };
                widgets::draw_moving(
                    &mut ui,
                    bounds,
                    &config.desktop.widgets,
                    &moving,
                    palettes,
                    view,
                );
            });
        if let Err(error) = drawn {
            norbanner_shell::log::line(&format!("could not draw the desktop: {error:#}"));
        }
        true
    }

    /// Follows the pointer over the layers: whether they take the mouse,
    /// and hover feedback.
    pub(super) fn desk_poll(&mut self) {
        if self.desks.is_empty() {
            return;
        }
        let mut point = POINT::default();
        // SAFETY: Out-pointer is a valid local.
        if unsafe { GetCursorPos(&mut point) }.is_err() {
            return;
        }
        for desk in &mut self.desks {
            let r = desk.rect;
            let inside =
                point.x >= r.left && point.x < r.right && point.y >= r.top && point.y < r.bottom;
            let logical = inside.then(|| desk.to_logical(point.x - r.left, point.y - r.top));
            let before = desk.pointer.and_then(|(x, y)| {
                desk.hits
                    .iter()
                    .rev()
                    .find(|h| h.rect.contains(x, y))
                    .map(|h| h.rect)
            });
            let after = logical.and_then(|(x, y)| {
                desk.hits
                    .iter()
                    .rev()
                    .find(|h| h.rect.contains(x, y))
                    .map(|h| h.rect)
            });
            // Entering or leaving a box redraws it too: an auto-hidden box
            // expands while the pointer is over it and rolls up when it
            // leaves.
            let fence_before = desk.pointer.and_then(|(x, y)| {
                desk.fences
                    .iter()
                    .find(|(_, r)| r.contains(x, y))
                    .map(|(key, _)| key.clone())
            });
            let fence_after = logical.and_then(|(x, y)| {
                desk.fences
                    .iter()
                    .find(|(_, r)| r.contains(x, y))
                    .map(|(key, _)| key.clone())
            });
            if before != after || fence_before != fence_after {
                desk.dirty = true;
            }
            desk.pointer = logical;
            desk.update_transparency(logical, point);
        }
        // Which item the pointer rests on, for the hover effect.
        let dragging = self.desk_icon_drag.is_some() || self.desk_band.is_some();
        let under = (!dragging)
            .then(|| {
                self.desks.iter().find_map(|desk| {
                    let (x, y) = desk.pointer?;
                    if desk.placed.iter().any(|(_, r)| r.contains(x, y)) {
                        return None;
                    }
                    desk.icons
                        .iter()
                        .find(|(_, r)| r.contains(x, y))
                        .map(|(id, _)| id.clone())
                })
            })
            .flatten();
        if under.as_deref() != self.desk_hover.as_ref().map(|(id, _)| id.as_str()) {
            let now = Instant::now();
            self.desk_hover_left = self.desk_hover.take().map(|(id, _)| (id, now));
            self.desk_hover = under.map(|id| (id, now));
            self.mark_desks_dirty();
        }
    }

    fn desk_action_at(&self, i: usize, x: f32, y: f32) -> Option<Action> {
        self.desks[i]
            .hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y))
            .and_then(|h| match &h.kind {
                HitKind::Click(action) => Some(action.clone()),
                _ => None,
            })
    }

    pub(super) fn desk_mouse_move(&mut self, i: usize, x: i32, y: i32) {
        let (lx, ly) = self.desks[i].to_logical(x, y);
        let fence_before = self.desks[i].pointer.and_then(|(px, py)| {
            self.desks[i]
                .fences
                .iter()
                .find(|(_, r)| r.contains(px, py))
                .map(|(key, _)| key.clone())
        });
        let fence_after = self.desks[i]
            .fences
            .iter()
            .find(|(_, r)| r.contains(lx, ly))
            .map(|(key, _)| key.clone());
        if fence_before != fence_after {
            self.desks[i].dirty = true;
        }
        self.desks[i].pointer = Some((lx, ly));
        if self.drag_band(i, (lx, ly)) || self.drag_fence(i, (lx, ly)) {
            return;
        }
        if let Some(drag) = &mut self.desk_icon_drag
            && drag.layer == i
        {
            let (dx, dy) = (lx - drag.from.0, ly - drag.from.1);
            if drag.moved || dx * dx + dy * dy > 36.0 {
                if !drag.moved {
                    drag.since = Some(Instant::now());
                }
                drag.moved = true;
                self.desks[i].dirty = true;
            }
            let held = drag.moved.then(|| (drag.ids.clone(), drag.anchor.clone()));
            // Over the bar or a folder (another window): it lights up where
            // they land, and the item is drawn there.
            let over = held.and_then(|(ids, anchor)| {
                let (n, drop, at) = self.bar_under(i, x, y)?;
                ids.iter()
                    .any(|id| super::lands(drop, id))
                    .then_some((n, drop, (anchor, at)))
            });
            for (n, screen) in self.screens.iter_mut().enumerate() {
                let (drop, ghost) = match &over {
                    Some((s, drop, ghost)) if *s == n => (Some(*drop), Some(ghost.clone())),
                    _ => (None, None),
                };
                if screen.bar_drop != drop || screen.desk_ghost != ghost {
                    screen.bar_drop = drop;
                    screen.desk_ghost = ghost;
                    screen.dirty = true;
                }
            }
            return;
        }
        let Some(mut drag) = self.desks[i].drag else {
            return;
        };
        if matches!(drag.grab, Grab::Wheel(_) | Grab::Shade(..)) {
            return self.pick_colour(i, drag, (lx, ly));
        }
        if !drag.moved {
            let (dx, dy) = (lx - drag.from.0, ly - drag.from.1);
            if dx * dx + dy * dy < 25.0 {
                return;
            }
            drag.moved = true;
            self.desks[i].drag = Some(drag);
            // Pressed on one of the widget's buttons but dragged: it moves
            // the widget, and the button does nothing on release.
            if self.desks[i].pressed.take().is_some() {
                self.desks[i].dirty = true;
            }
        }
        let (bounds, safe) = self.widget_space(&self.desks[i]);
        let Some(widget) = self.config.desktop.widgets.get_mut(drag.widget) else {
            return;
        };
        let (dx, dy) = (lx - drag.from.0, ly - drag.from.1);
        let snap = |v: f32| (v / GRID).round() * GRID;
        match drag.grab {
            Grab::Move => {
                // Never under the bar or the frame, on any edge.
                let x = snap(drag.start.x + dx)
                    .clamp(safe.x, (safe.right() - drag.start.w).max(safe.x));
                let y = snap(drag.start.y + dy)
                    .clamp(safe.y, (safe.bottom() - drag.start.h).max(safe.y));
                widget.x = x / bounds.w;
                widget.y = y / bounds.h;
            }
            Grab::Resize => {
                let (min_w, min_h) = widget_min_size(&widget.kind, &widget.style);
                widget.width =
                    snap(drag.start.w + dx).clamp(min_w, (safe.right() - drag.start.x).max(min_w));
                widget.height =
                    snap(drag.start.h + dy).clamp(min_h, (safe.bottom() - drag.start.y).max(min_h));
            }
            Grab::Date => {
                let x = snap(drag.start.x + dx)
                    .clamp(safe.x, (safe.right() - drag.start.w).max(safe.x));
                let y = snap(drag.start.y + dy)
                    .clamp(safe.y, (safe.bottom() - drag.start.h).max(safe.y));
                widget.date_x = x / bounds.w;
                widget.date_y = y / bounds.h;
            }
            Grab::DateSize => {
                // Its corner stays where it is.
                widget.date_x = drag.start.x / bounds.w;
                widget.date_y = drag.start.y / bounds.h;
                widget.date_size = ((drag.start.h + dy) / 1.5).clamp(10.0, 160.0);
            }
            Grab::Wheel(_) | Grab::Shade(..) => {}
        }
        self.desks[i].dirty = true;
    }

    /// What a press at `at` takes hold of on a widget, or on its date when
    /// `r`, the place pressed, is the date's own.
    fn grab_at(&self, i: usize, widget: usize, r: Rect, at: (f32, f32)) -> Grab {
        let whole = self.desks[i].placed.iter().find(|(n, _)| *n == widget);
        let date = whole.is_some_and(|(_, first)| *first != r);
        let grip = self.desk_editing && widgets::grip(r).contains(at.0, at.1);
        match (date, grip) {
            (false, false) => Grab::Move,
            (false, true) => Grab::Resize,
            (true, false) => Grab::Date,
            (true, true) => Grab::DateSize,
        }
    }

    pub(super) fn desk_mouse_down(&mut self, i: usize, x: i32, y: i32, right: bool) {
        let (lx, ly) = self.desks[i].to_logical(x, y);
        self.desks[i].pointer = Some((lx, ly));
        if right {
            return;
        }
        // On the inspector's colours: picked from the press on.
        let colour = self.desks[i]
            .hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(lx, ly) && !matches!(h.kind, HitKind::Scroll(_)))
            .and_then(|h| match h.kind {
                HitKind::ColorWheel(widget, value) => Some((widget, Grab::Wheel(value), h.rect)),
                HitKind::ColorShade(widget, hue, sat) => {
                    Some((widget, Grab::Shade(hue, sat), h.rect))
                }
                _ => None,
            });
        if let Some((widget, grab, start)) = colour {
            let drag = Drag {
                widget,
                grab,
                from: (lx, ly),
                start,
                moved: true,
            };
            self.desk_list = None;
            self.desks[i].drag = Some(drag);
            return self.pick_colour(i, drag, (lx, ly));
        }
        if let Some(action) = self.desk_action_at(i, lx, ly) {
            self.desks[i].pressed = Some(action);
            self.desks[i].dirty = true;
            // On a widget, the press may still become a drag that moves it
            // (a click opens the player; dragging the player moves it).
            if !self.desk_editing
                && let Some((widget, r)) = self.desks[i]
                    .placed
                    .iter()
                    .rev()
                    .find(|(_, r)| r.contains(lx, ly))
                    .copied()
            {
                let grab = self.grab_at(i, widget, r, (lx, ly));
                self.desks[i].drag = Some(Drag {
                    widget,
                    grab,
                    from: (lx, ly),
                    start: r,
                    moved: false,
                });
            }
            return;
        }
        if !self.desk_editing {
            // A widget moves by dragging it, without editing the desktop.
            if let Some((widget, r)) = self.desks[i]
                .placed
                .iter()
                .rev()
                .find(|(_, r)| r.contains(lx, ly))
                .copied()
            {
                let grab = self.grab_at(i, widget, r, (lx, ly));
                self.desks[i].drag = Some(Drag {
                    widget,
                    grab,
                    from: (lx, ly),
                    start: r,
                    moved: false,
                });
                return;
            }
            // A box's title or corner comes first, even over an icon.
            if self.press_fence(i, (lx, ly)) {
                return;
            }
            let icon = self.desks[i]
                .icons
                .iter()
                .find(|(_, r)| r.contains(lx, ly))
                .map(|(id, _)| id.clone());
            match icon {
                Some(id) => self.press_icon(i, id, (lx, ly)),
                None => self.press_empty(i, (lx, ly)),
            }
            return;
        }
        let under = self.desks[i]
            .placed
            .iter()
            .rev()
            .find(|(_, r)| r.contains(lx, ly))
            .copied();
        // A press on bare desktop while editing closes the inspector.
        if under.is_none() {
            self.focus_widget(None);
            self.desks[i].dirty = true;
        }
        if let Some((widget, r)) = under {
            self.focus_widget(Some(widget));
            let grab = self.grab_at(i, widget, r, (lx, ly));
            self.desks[i].drag = Some(Drag {
                widget,
                grab,
                from: (lx, ly),
                start: r,
                moved: false,
            });
        }
    }

    /// The screen whose bar (or open folder) is under the point (`x`, `y`)
    /// of desktop layer `i` (its window's pixels), where a drop there lands,
    /// and the point in that screen's logical pixels.
    fn bar_under(&self, i: usize, x: i32, y: i32) -> Option<(usize, BarDrop, (f32, f32))> {
        let rect = self.desks[i].rect;
        let (px, py) = (rect.left + x, rect.top + y);
        let side = self.config.bar.side;
        self.screens.iter().enumerate().find_map(|(n, s)| {
            let inside =
                px >= s.rect.left && px < s.rect.right && py >= s.rect.top && py < s.rect.bottom;
            if !inside {
                return None;
            }
            let (lx, ly) = s.to_logical(px - s.rect.left, py - s.rect.top);
            s.drop_at(lx, ly, side).map(|drop| (n, drop, (lx, ly)))
        })
    }

    pub(super) fn desk_mouse_up(&mut self, i: usize, x: i32, y: i32, right: bool) {
        let (lx, ly) = self.desks[i].to_logical(x, y);
        let pressed = self.desks[i].pressed.take();
        self.desks[i].dirty = true;
        if let Some(drag) = self.desks[i].drag.take() {
            if drag.moved {
                // (A colour moves nothing, and a date can go anywhere.)
                if matches!(drag.grab, Grab::Move | Grab::Resize) {
                    self.settle_widget(i, drag);
                }
                self.save_desktop();
                return;
            }
            if pressed.is_none() {
                if self.desk_note.is_some() {
                    self.finish_note();
                }
                return;
            }
            // Not moved, on a button: a plain click, handled below.
        }
        if self.desk_band.take().is_some() {
            self.mark_desks_dirty();
            return;
        }
        if self.drop_fence() {
            return;
        }
        if let Some(drag) = self.desk_icon_drag.take() {
            for screen in &mut self.screens {
                if screen.bar_drop.take().is_some() | screen.desk_ghost.take().is_some() {
                    screen.dirty = true;
                }
            }
            // Let go over the bar: pinned (or put in the folder under the
            // pointer), not moved on the desktop.
            if drag.moved
                && let Some((_, drop, _)) = self.bar_under(i, x, y)
            {
                self.drop_on_bar(drop, &drag.ids);
                self.mark_desks_dirty();
                return;
            }
            if drag.moved {
                self.drop_icons(i, &drag, (lx, ly));
            } else {
                self.click_icon(&drag.anchor);
            }
            return;
        }
        if right {
            self.desk_menu(i, lx, ly, x, y);
            return;
        }
        let released = self.desk_action_at(i, lx, ly);
        if let (Some(pressed), Some(released)) = (pressed, released)
            && pressed == released
        {
            self.perform(pressed);
        } else if self.desk_note.is_some() {
            // A click elsewhere ends writing.
            self.finish_note();
        }
    }

    /// Scrolls the box under the pointer on desktop `i` (the wheel's
    /// coordinates are the screen's, not the window's).
    pub(super) fn desk_scroll(&mut self, i: usize, x: i32, y: i32, delta: i32) {
        let rect = self.desks[i].rect;
        let (lx, ly) = self.desks[i].to_logical(x - rect.left, y - rect.top);
        let Some((key, _)) = self.desks[i]
            .fences
            .iter()
            .find(|(_, r)| r.contains(lx, ly))
            .cloned()
        else {
            return;
        };
        // A notch of the wheel moves a row; the layout clamps the rest.
        let step = -delta as f32 / 120.0 * widgets::icon_cell(self.config.desktop.icon_size_px()).1;
        let offset = self.fence_scroll.entry(key).or_insert(0.0);
        *offset = (*offset + step).max(0.0);
        self.desks[i].dirty = true;
    }

    /// A right-click on the desktop: the menu of the widget or item under
    /// the pointer, or the desktop's own.
    fn desk_menu(&mut self, i: usize, lx: f32, ly: f32, x: i32, y: i32) {
        let at = (self.desks[i].rect.left + x, self.desks[i].rect.top + y);
        let widget = self.desks[i]
            .placed
            .iter()
            .rev()
            .find(|(_, r)| r.contains(lx, ly))
            .map(|(w, _)| *w);
        if let Some(widget) = widget {
            return self.widget_menu(i, widget, at);
        }
        let icon = self.desks[i]
            .icons
            .iter()
            .find(|(_, r)| r.contains(lx, ly))
            .map(|(id, _)| id.clone());
        if let Some(id) = icon {
            if !self.desk_selected.contains(&id) {
                self.desk_selected = vec![id];
                self.mark_desks_dirty();
            }
            return self.icon_menu(i, at);
        }
        let fence = self.desks[i]
            .fences
            .iter()
            .find(|(_, r)| r.contains(lx, ly))
            .map(|(key, _)| key.clone());
        if let Some(key) = fence {
            return self.fence_menu(i, &key, at);
        }
        self.desktop_menu(i, at);
    }

    fn show_menu(&self, i: usize, at: (i32, i32), entries: &[Entry]) -> Option<u32> {
        crate::menu::show_entries(self.menu_ctx(), self.desks[i].hwnd, at.0, at.1, entries)
    }

    /// A widget's menu: its style, the pieces it shows, its colour,
    /// background and tilt; editing the desktop; removing it.
    fn widget_menu(&mut self, i: usize, index: usize, at: (i32, i32)) {
        let Some(widget) = self.config.desktop.widgets.get(index).cloned() else {
            return;
        };
        let s = strings::text();
        let styles: &[&str] = WIDGET_STYLES
            .iter()
            .find(|(k, _)| *k == widget.kind)
            .map_or(&[], |(_, styles)| styles);
        let parts: &[(&str, bool)] = WIDGET_PARTS
            .iter()
            .find(|(k, _)| *k == widget.kind)
            .map_or(&[], |(_, parts)| parts);
        let mut entries = Vec::new();
        if styles.len() > 1 {
            entries.push(Entry::SubIcon(
                word("menu_style").into(),
                crate::icons::BRUSH,
                styles
                    .iter()
                    .enumerate()
                    .map(|(n, style)| {
                        Entry::Check(100 + n as u32, word(style).into(), widget.style == *style)
                    })
                    .collect(),
            ));
        }
        if widget.kind == "clock" {
            entries.push(Entry::Check(5, word("depth").into(), widget.depth));
            if widget.shows("date") {
                entries.push(Entry::Check(6, word("date_free").into(), widget.date_free));
            }
        }
        if !parts.is_empty() {
            entries.push(Entry::SubIcon(
                word("menu_show").into(),
                crate::icons::APPS,
                parts
                    .iter()
                    .enumerate()
                    .map(|(n, (part, _))| {
                        Entry::Check(200 + n as u32, word(part).into(), widget.shows(part))
                    })
                    .collect(),
            ));
        }
        entries.push(Entry::SubIcon(
            word("menu_color").into(),
            crate::icons::PALETTE,
            COLORS
                .iter()
                .enumerate()
                .map(|(n, c)| Entry::Check(300 + n as u32, word(c).into(), widget.color == *c))
                .collect(),
        ));
        entries.push(Entry::SubIcon(
            word("menu_background").into(),
            crate::icons::WALLPAPER,
            BACKGROUNDS
                .iter()
                .enumerate()
                .map(|(n, b)| Entry::Check(400 + n as u32, word(b).into(), widget.background == *b))
                .collect(),
        ));
        if matches!(widget.kind.as_str(), "clock" | "lyrics") {
            let mut fonts = vec![Entry::Check(
                600,
                word("font_theme").into(),
                widget.font.is_empty(),
            )];
            // Windows' picks and the fonts the user installed (ids 601…699).
            fonts.extend(
                crate::render::paint::faces()
                    .into_iter()
                    .take(99)
                    .enumerate()
                    .map(|(n, f)| {
                        let chosen = widget.font == f;
                        Entry::Check(601 + n as u32, f, chosen)
                    }),
            );
            entries.push(Entry::SubIcon(
                word("menu_font").into(),
                crate::icons::SORT_BY_ALPHA,
                fonts,
            ));
        }
        // Where the playing song's lyrics come from.
        let playing = self.state.media.as_ref().and_then(super::song_of);
        if (widget.kind == "lyrics" || (widget.kind == "music" && widget.shows("lyrics")))
            && let Some(song) = &playing
            && let Some(sources) = self.lyrics_entries(song)
        {
            entries.push(Entry::SubIcon(
                word("lyrics_source").into(),
                crate::icons::CHAT,
                sources,
            ));
        }
        let drip = widget.kind == "music" && widget.style == "drip";
        if drip {
            entries.push(Entry::SubIcon(
                word("drip_rate").into(),
                crate::icons::WATER_DROP,
                crate::modules::drip::RATES
                    .iter()
                    .enumerate()
                    .map(|(n, rate)| {
                        Entry::Check(
                            700 + n as u32,
                            word(&format!("drip_{rate}")).into(),
                            widget.drip == *rate,
                        )
                    })
                    .collect(),
            ));
        }
        entries.push(Entry::SubIcon(
            word("menu_tilt").into(),
            crate::icons::DEPLOYED_CODE,
            TILTS
                .iter()
                .enumerate()
                .map(|(n, (deg, key))| {
                    Entry::Check(
                        500 + n as u32,
                        word(key).into(),
                        (widget.tilt - deg).abs() < 0.5,
                    )
                })
                .collect(),
        ));
        entries.push(Entry::SubIcon(
            word("menu_tilt_y").into(),
            crate::icons::DEPLOYED_CODE,
            PITCHES
                .iter()
                .enumerate()
                .map(|(n, (deg, key))| {
                    Entry::Check(
                        800 + n as u32,
                        word(key).into(),
                        (widget.tilt_y - deg).abs() < 0.5,
                    )
                })
                .collect(),
        ));
        entries.push(Entry::Separator);
        entries.push(Entry::Icon(
            1,
            (if self.desk_editing {
                s.desk_done
            } else {
                s.desk_edit
            })
            .into(),
            crate::icons::BRUSH,
        ));
        if widget.kind == "notes" {
            entries.push(Entry::Icon(
                4,
                word("notes_folder").into(),
                crate::icons::FOLDER,
            ));
        }
        entries.push(Entry::Icon(2, s.desk_remove.into(), crate::icons::CLOSE));
        let Some(chosen) = self.show_menu(i, at, &entries) else {
            return;
        };
        match chosen {
            1 => self.perform(Action::Desk(Desk::Edit(!self.desk_editing))),
            2 => self.perform(Action::Desk(Desk::Remove(index))),
            4 => self.perform(Action::Desk(Desk::NotesFolder)),
            5 => self.perform(Action::Desk(Desk::ToggleDepth(index))),
            6 => self.perform(Action::Desk(Desk::ToggleDate(index))),
            n if n >= super::LYRICS_MENU => {
                if let Some(song) = playing {
                    self.lyrics_chosen(&song, n);
                }
            }
            n => {
                let Some(w) = self.config.desktop.widgets.get_mut(index) else {
                    return;
                };
                let k = (n % 100) as usize;
                match n / 100 {
                    1 => {
                        if let Some(style) = styles.get(k) {
                            w.style = (*style).to_string();
                            // Each style has its own designed size.
                            let (width, height) = widget_size(&w.kind, style);
                            w.width = width;
                            w.height = height;
                        }
                    }
                    2 => {
                        if let Some((part, _)) = parts.get(k) {
                            let on = w.shows(part);
                            w.set_part(part, !on);
                        }
                    }
                    3 => {
                        if let Some(c) = COLORS.get(k) {
                            w.color = (*c).to_string();
                        }
                    }
                    4 => {
                        if let Some(b) = BACKGROUNDS.get(k) {
                            w.background = (*b).to_string();
                        }
                    }
                    5 => {
                        if let Some((deg, _)) = TILTS.get(k) {
                            w.tilt = *deg;
                        }
                    }
                    8 => {
                        if let Some((deg, _)) = PITCHES.get(k) {
                            w.tilt_y = *deg;
                        }
                    }
                    7 => {
                        if let Some(rate) = crate::modules::drip::RATES.get(k) {
                            w.drip = (*rate).to_string();
                        }
                    }
                    6 => {
                        w.font = match k {
                            0 => String::new(),
                            k => crate::render::paint::faces()
                                .get(k - 1)
                                .cloned()
                                .unwrap_or_default(),
                        };
                    }
                    _ => return,
                }
                // A widget that grew may now sit on another: it moves aside.
                self.settle_after_resize(i, index);
                self.save_desktop();
                // Lyrics may have just been asked for.
                self.sync_lyrics();
                self.mark_desks_dirty();
            }
        }
    }

    /// The desktop's own menu: widgets, icons, the wallpaper and settings
    /// first, then Windows' (New, Paste, Display settings, Personalize…).
    fn desktop_menu(&mut self, i: usize, at: (i32, i32)) {
        let s = strings::text();
        let names: [&str; widgets::KINDS.len()] = [
            s.w_clock,
            s.w_music,
            word("lyrics"),
            s.w_calendar,
            s.w_notes,
            s.w_system,
            "Claude",
            word("visualizer"),
        ];
        let entries = vec![
            Entry::SubIcon(
                word("add_widget").into(),
                crate::icons::APPS,
                names
                    .iter()
                    .zip(WIDGET_GLYPHS)
                    .enumerate()
                    .map(|(n, (name, glyph))| Entry::Icon(600 + n as u32, (*name).into(), glyph))
                    .collect(),
            ),
            Entry::Icon(
                1,
                (if self.desk_editing {
                    s.desk_done
                } else {
                    s.desk_edit
                })
                .into(),
                crate::icons::BRUSH,
            ),
            Entry::Check(5, word("show_icons").into(), self.config.desktop.icons),
            Entry::Check(
                11,
                word("neon_frame").into(),
                self.config.appearance.neon_frame,
            ),
            Entry::Check(
                14,
                word("liquid_glass").into(),
                self.config.theme.liquid_glass,
            ),
            self.organize_entry(),
            Entry::Separator,
            Entry::Icon(3, word("refresh").into(), crate::icons::CACHED),
            Entry::Icon(4, word("open_desktop_folder").into(), crate::icons::FOLDER),
            Entry::Icon(6, word("wallpapers").into(), crate::icons::WALLPAPER),
            Entry::Icon(12, word("live_wallpaper").into(), crate::icons::WALLPAPER),
            Entry::Icon(8, word("norbanner_settings").into(), crate::icons::SETTINGS),
        ];
        // With more than one arrangement of screens saved: copy this one.
        let mut entries = entries;
        if !self.config.desktop.live_wallpaper.is_empty()
            && let Some(at) = entries
                .iter()
                .position(|e| matches!(e, Entry::Icon(12, ..)))
        {
            entries.insert(
                at + 1,
                Entry::Icon(13, word("live_wallpaper_off").into(), crate::icons::CLOSE),
            );
        }
        if self
            .config
            .desktop
            .layouts
            .keys()
            .any(|k| *k != self.config.desktop.layout_key)
        {
            entries.insert(
                entries.len() - 1,
                Entry::Icon(9, word("sync_layouts").into(), crate::icons::CACHED),
            );
        }
        let choice = crate::menu::show_shell(
            self.menu_ctx(),
            self.desks[i].hwnd,
            at.0,
            at.1,
            &crate::menu::ShellTarget::Background,
            &entries,
            true,
        );
        let crate::menu::ShellChoice::Ours(chosen) = choice else {
            // A new file or a paste shows in the folder within a moment.
            self.request_desk_items();
            return;
        };
        if self.organize(chosen) {
            return;
        }
        match chosen {
            n if (600..607).contains(&n) => {
                let kind = widgets::KINDS[(n - 600) as usize].to_string();
                self.perform(Action::Desk(Desk::Add(kind, self.desk_number(i))));
            }
            1 => self.perform(Action::Desk(Desk::Edit(!self.desk_editing))),
            3 => {
                self.request_desk_items();
                self.wallpaper_changed(true);
            }
            4 => {
                if let Some(folder) = desktop_items::folders().into_iter().next() {
                    open_item(folder.to_string_lossy().to_string());
                }
            }
            5 => {
                self.perform(Action::ToggleDesktopIcons);
            }
            6 => {
                self.open_launcher_at("wallpaper ");
            }
            8 => self.perform(Action::OpenSettings),
            9 => self.sync_layouts(),
            11 => self.perform(Action::ToggleNeon),
            14 => self.perform(Action::ToggleLiquidGlass),
            // An animated wallpaper: a GIF or a video, behind everything.
            12 => {
                self.pick_live_wallpaper(self.desks[i].hwnd);
            }
            13 => self.stop_live_wallpaper(),
            _ => {}
        }
    }

    /// After a widget changed size from the inspector: on the screen it
    /// shows on, moved aside if it now touches another.
    fn settle_on_screen(&mut self, index: usize) {
        let Some(screen) = self.config.desktop.widgets.get(index).map(|w| w.screen) else {
            return;
        };
        if let Some(i) = (0..self.desks.len()).find(|&i| self.desk_number(i) == screen) {
            self.settle_after_resize(i, index);
        }
    }

    /// A widget that grew (a new style needs more room) and now touches
    /// another moves to the nearest free place.
    fn settle_after_resize(&mut self, i: usize, index: usize) {
        let Some(r) = self.config.desktop.widgets.get(index).map(|w| {
            let (bounds, safe) = self.widget_space(&self.desks[i]);
            widgets::rect_of(w, bounds, safe)
        }) else {
            return;
        };
        self.settle_widget(
            i,
            Drag {
                widget: index,
                grab: Grab::Move,
                from: (0.0, 0.0),
                start: r,
                moved: true,
            },
        );
    }

    /// After a move or resize: a widget that ended up on another moves to
    /// the nearest free place (or, resized, goes back to its size).
    fn settle_widget(&mut self, i: usize, drag: Drag) {
        let (bounds, safe) = self.widget_space(&self.desks[i]);
        let number = self.desk_number(i);
        let others: Vec<Rect> = self
            .config
            .desktop
            .widgets
            .iter()
            .enumerate()
            .filter(|(n, w)| *n != drag.widget && w.screen == number)
            .map(|(_, w)| widgets::rect_of(w, bounds, safe))
            .collect();
        let Some(widget) = self.config.desktop.widgets.get_mut(drag.widget) else {
            return;
        };
        let r = widgets::rect_of(widget, bounds, safe);
        if !widgets::overlaps(r, &others) {
            return;
        }
        match drag.grab {
            Grab::Move => {
                let spot = widgets::free_spot(r, safe, &others).unwrap_or(drag.start);
                widget.x = spot.x / bounds.w;
                widget.y = spot.y / bounds.h;
            }
            Grab::Resize => {
                widget.width = drag.start.w;
                widget.height = drag.start.h;
            }
            _ => {}
        }
        self.desks[i].dirty = true;
    }

    /// The colour under the pointer on the inspector's wheel or slider, on
    /// the widget at once (saved when let go).
    fn pick_colour(&mut self, i: usize, drag: Drag, (x, y): (f32, f32)) {
        use crate::modules::inspector::{shade_colour, wheel_colour};
        let colour = match drag.grab {
            Grab::Wheel(value) => wheel_colour(drag.start, x, y, value),
            Grab::Shade(hue, sat) => shade_colour(drag.start, x, hue, sat),
            _ => return,
        };
        if let Some(w) = self.config.desktop.widgets.get_mut(drag.widget)
            && w.color != colour
        {
            w.color = colour;
            self.desks[i].dirty = true;
        }
    }

    /// Picks the widget the inspector shows, from its top.
    fn focus_widget(&mut self, index: Option<usize>) {
        if self.desk_focus != index {
            self.desk_panel_scroll = 0.0;
        }
        self.desk_focus = index;
        self.desk_list = None;
    }

    pub(super) fn desk_perform(&mut self, action: Desk) {
        // Any choice closes the open list; scrolling it does not.
        if !matches!(action, Desk::ScrollList(_)) {
            self.desk_list = None;
        }
        match action {
            Desk::OpenList(list, scroll) => {
                self.desk_list = Some(list);
                self.desk_list_scroll = scroll.max(0) as f32;
            }
            // Regions, not orders: see `desk_wheel`.
            Desk::CloseList | Desk::ScrollPanel(_) | Desk::ScrollList(_) => {}
            Desk::ToggleDate(index) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.date_free = !w.date_free;
                    self.save_desktop();
                }
            }
            Desk::ToggleDepth(index) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.depth = !w.depth;
                    self.save_desktop();
                    // Looked for now, not on the next second.
                    self.keep_subject();
                }
            }
            Desk::Edit(on) => {
                if !self.config.desktop.enabled {
                    return;
                }
                self.finish_note();
                self.desk_editing = on;
                self.desk_focus = None;
                let ids = self.desk_ids();
                for desk in &mut self.desks {
                    desk.set_raised(on, &ids);
                    if !on {
                        // The edit frame must be painted away even when
                        // something "covers" the desktop and the usual draw
                        // would skip it: otherwise the toolbar stays on
                        // screen, still answering clicks.
                        desk.covered = false;
                        desk.dirty = true;
                    }
                }
                if on {
                    self.close_keyboard_drawers();
                } else {
                    self.save_desktop();
                }
            }
            Desk::Add(kind, screen) => {
                let style = WIDGET_STYLES
                    .iter()
                    .find(|(k, _)| *k == kind)
                    .and_then(|(_, styles)| styles.first())
                    .copied()
                    .unwrap_or_default();
                let (width, height) = widget_size(&kind, style);
                // New widgets cascade from the middle, so they never stack.
                let n = self
                    .config
                    .desktop
                    .widgets
                    .iter()
                    .filter(|w| w.screen == screen)
                    .count() as f32;
                let offset = (n % 6.0) * 0.03;
                let mut widget = Widget {
                    kind,
                    style: style.to_string(),
                    screen,
                    x: 0.35 + offset,
                    y: 0.25 + offset,
                    width,
                    height,
                    ..Widget::default()
                };
                // Never on top of another widget.
                if let Some(i) = (0..self.desks.len()).find(|&i| self.desk_number(i) == screen) {
                    let (bounds, safe) = self.widget_space(&self.desks[i]);
                    let others: Vec<Rect> = self
                        .config
                        .desktop
                        .widgets
                        .iter()
                        .filter(|w| w.screen == screen)
                        .map(|w| widgets::rect_of(w, bounds, safe))
                        .collect();
                    if let Some(spot) =
                        widgets::free_spot(widgets::rect_of(&widget, bounds, safe), safe, &others)
                    {
                        widget.x = spot.x / bounds.w;
                        widget.y = spot.y / bounds.h;
                    }
                }
                self.config.desktop.widgets.push(widget);
                self.save_desktop();
            }
            Desk::Remove(index) => {
                if index < self.config.desktop.widgets.len() {
                    // Its note stays kept: any notes widget can open it.
                    self.keep_note(index);
                    self.state.notes.scroll.clear();
                    self.config.desktop.widgets.remove(index);
                    self.desk_focus = None;
                    self.desk_note = None;
                    self.save_desktop();
                }
            }
            Desk::Select(index) => {
                let len = self.config.desktop.widgets.len();
                self.focus_widget(index.filter(|&i| i < len));
            }
            Desk::SetStyle(index, style) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    let (width, height) = widget_size(&w.kind, &style);
                    w.style = style;
                    w.width = width;
                    w.height = height;
                    self.settle_on_screen(index);
                    self.save_desktop();
                    self.sync_lyrics();
                }
            }
            Desk::SetColor(index, color) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.color = color;
                    self.save_desktop();
                }
            }
            Desk::SetBackground(index, background) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.background = background;
                    self.save_desktop();
                }
            }
            Desk::SetTilt(index, degrees) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.tilt = degrees as f32;
                    self.save_desktop();
                }
            }
            Desk::SetTiltY(index, degrees) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.tilt_y = degrees as f32;
                    self.save_desktop();
                }
            }
            Desk::SetFont(index, font) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.font = font;
                    self.save_desktop();
                }
            }
            Desk::TogglePart(index, part) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    let on = w.shows(&part);
                    w.set_part(&part, !on);
                    self.save_desktop();
                }
            }
            Desk::ResetSize(index) => {
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    let (width, height) = widget_size(&w.kind, &w.style);
                    w.width = width;
                    w.height = height;
                    self.settle_on_screen(index);
                    self.save_desktop();
                }
            }
            Desk::OpenNote(index, id) => {
                self.finish_note();
                self.keep_note(index);
                let Some(text) = self.state.notes.get(id).map(|n| n.text.clone()) else {
                    return;
                };
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.note = id;
                    w.text = text;
                }
                self.state.notes.scroll.remove(&index);
                self.save_desktop();
                self.perform(Action::Desk(Desk::WriteNote(index)));
            }
            Desk::NewNote(index) => {
                self.finish_note();
                self.keep_note(index);
                if let Some(w) = self.config.desktop.widgets.get_mut(index) {
                    w.note = 0;
                    w.text.clear();
                }
                self.save_desktop();
                self.perform(Action::Desk(Desk::WriteNote(index)));
            }
            Desk::DeleteNote(id) => {
                self.state.notes.remove(id);
                let mut shown = false;
                for w in &mut self.config.desktop.widgets {
                    if w.kind == "notes" && w.note == id {
                        w.note = 0;
                        w.text.clear();
                        shown = true;
                    }
                }
                if shown {
                    self.save_desktop();
                }
            }
            Desk::ScrollNotes(index, step) => {
                let Some(w) = self.config.desktop.widgets.get(index) else {
                    return;
                };
                let others = self
                    .state
                    .notes
                    .list
                    .iter()
                    .filter(|n| n.id != w.note)
                    .count();
                let reach = (others as f32 * (widgets::NOTE_CHIP + widgets::NOTE_GAP)
                    - (w.width - 80.0))
                    .max(0.0);
                let at = self.state.notes.scroll.entry(index).or_insert(0.0);
                *at = (*at + step as f32 * (widgets::NOTE_CHIP + widgets::NOTE_GAP))
                    .clamp(0.0, reach);
            }
            Desk::NotesFolder => {
                let folder = crate::notes::Notes::folder();
                let _ = std::fs::create_dir_all(&folder);
                let _ = std::process::Command::new("explorer.exe")
                    .arg(folder)
                    .spawn();
            }
            Desk::WriteNote(index) => {
                if self.desk_note == Some(index) {
                    return;
                }
                self.finish_note();
                let Some(widget) = self.config.desktop.widgets.get(index) else {
                    return;
                };
                let screen = widget.screen;
                let Some(i) = (0..self.desks.len()).find(|&i| self.desk_number(i) == screen) else {
                    return;
                };
                self.desk_note = Some(index);
                let desk = &mut self.desks[i];
                desk.set_activatable(true);
                // SAFETY: Takes the keyboard for our own window.
                unsafe {
                    let _ = SetForegroundWindow(desk.hwnd);
                }
            }
        }
        self.mark_desks_dirty();
    }

    /// Ends writing a note and keeps what was written.
    pub(super) fn finish_note(&mut self) {
        let Some(index) = self.desk_note.take() else {
            return;
        };
        self.keep_note(index);
        for desk in &mut self.desks {
            desk.set_activatable(false);
        }
        self.save_desktop();
        self.mark_desks_dirty();
    }

    /// A key while a note is being written; `true` if the note took it.
    pub(super) fn note_key(&mut self, vk: u16, ctrl: bool) -> bool {
        let Some(index) = self.desk_note else {
            return false;
        };
        let vk = VIRTUAL_KEY(vk);
        let Some(widget) = self.config.desktop.widgets.get_mut(index) else {
            self.desk_note = None;
            return false;
        };
        match vk {
            VK_ESCAPE => {
                self.finish_note();
                return true;
            }
            VK_BACK => {
                if ctrl {
                    // A whole word, as text boxes do.
                    let trimmed = widget.text.trim_end().len();
                    let cut = widget.text[..trimmed]
                        .rfind(char::is_whitespace)
                        .map_or(0, |at| at + 1);
                    widget.text.truncate(cut);
                } else {
                    widget.text.pop();
                }
            }
            VK_RETURN => widget.text.push('\n'),
            VK_V if ctrl => {
                if let Some(pasted) = super::clipboard_text(self.control) {
                    widget.text.push_str(&pasted.replace("\r\n", "\n"));
                }
            }
            _ => return true,
        }
        self.keep_note(index);
        self.mark_desks_dirty();
        true
    }

    /// A typed character while a note is being written.
    pub(super) fn note_char(&mut self, c: char) -> bool {
        let Some(index) = self.desk_note else {
            return false;
        };
        if c.is_control() {
            return true;
        }
        if let Some(widget) = self.config.desktop.widgets.get_mut(index)
            && widget.text.chars().count() < 4000
        {
            widget.text.push(c);
        }
        self.keep_note(index);
        self.mark_desks_dirty();
        true
    }

    /// Keeps notes widget `index`'s text in the notes store (saved at once,
    /// so nothing written is lost), giving a new note its identity.
    pub(super) fn keep_note(&mut self, index: usize) {
        if let Some(w) = self.config.desktop.widgets.get_mut(index)
            && w.kind == "notes"
        {
            w.note = self.state.notes.keep(w.note, &w.text);
        }
    }

    /// Puts every notes widget's text in the notes store (at start: older
    /// widgets had their note only in themselves).
    pub(super) fn adopt_notes(&mut self) {
        let mut changed = false;
        for w in &mut self.config.desktop.widgets {
            if w.kind == "notes" {
                let id = self.state.notes.keep(w.note, &w.text);
                changed |= id != w.note;
                w.note = id;
            }
        }
        if changed {
            self.save_desktop();
        }
    }

    /// The wheel over the desktop: scrolls a notes widget's strip.
    pub(super) fn desk_wheel(&mut self, i: usize, x: i32, y: i32, delta: i32) {
        let desk = &self.desks[i];
        // Wheel coordinates are screen coordinates.
        let (lx, ly) = desk.to_logical(x - desk.rect.left, y - desk.rect.top);
        let target = desk
            .hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(lx, ly) && matches!(h.kind, HitKind::Scroll(_)))
            .and_then(|h| match &h.kind {
                HitKind::Scroll(Action::Desk(target)) => Some(target.clone()),
                _ => None,
            });
        // Clamped from where it shows: what can be scrolled may have shrunk.
        let moved = |at: f32, most: i32| {
            let most = most as f32;
            (at.min(most) - delta as f32 / 120.0 * 56.0).clamp(0.0, most)
        };
        match target {
            Some(Desk::ScrollNotes(index, _)) => {
                let step = if delta > 0 { -1 } else { 1 };
                self.perform(Action::Desk(Desk::ScrollNotes(index, step)));
            }
            Some(Desk::ScrollPanel(most)) => {
                // An open list would be left behind.
                self.desk_list = None;
                self.desk_panel_scroll = moved(self.desk_panel_scroll, most);
                self.desks[i].dirty = true;
            }
            Some(Desk::ScrollList(most)) => {
                self.desk_list_scroll = moved(self.desk_list_scroll, most);
                self.desks[i].dirty = true;
            }
            _ => {}
        }
    }

    /// Writes the widgets to `shell.json`.
    pub(super) fn save_desktop(&mut self) {
        let widgets = self.config.desktop.widgets.clone();
        self.save_config(|c| c.desktop.widgets = widgets);
    }
}

/// Opens a desktop item (or a folder, or a settings page) as Explorer
/// would, off the UI thread: some take a moment to start.
pub(super) fn open_item(id: String) {
    let _ = thread::Builder::new().name("open".into()).spawn(move || {
        // SAFETY: COM for this worker thread only.
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            )
        };
        desktop_items::open(&id);
    });
}
