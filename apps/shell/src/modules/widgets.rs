//! Norbanner's desktop: the wallpaper, the Desktop folder's icons and the
//! widgets (clocks, what is playing and its lyrics, the month, notes and
//! the system's load), drawn in the theme's colours over frosted glass,
//! flat or turned in depth.
//!
//! In edit mode each widget can be dragged, resized from its corner,
//! restyled, recoloured or removed, and a toolbar adds new ones.

use std::f32::consts::{PI, TAU};
use std::time::Instant;

use norbanner_config::{Config, Side, Widget};
use norbanner_core::{calendar, geom::Rect};
use norbanner_shell::sysinfo::format_bytes;
use norbanner_theme::{Color, Palette};

use crate::{
    actions::{Action, Desk, DeskList},
    icons,
    media::{Control, Repeat},
    render::paint::TextStyle,
    state::{self, format_date},
    strings::text,
    ui::Ui,
};

/// Kinds the toolbar can add, in its order.
pub const KINDS: [&str; 8] = [
    "clock",
    "music",
    "lyrics",
    "calendar",
    "notes",
    "system",
    "claude",
    "visualizer",
];

/// Size of an icon's cell on the desktop, in logical pixels.
pub const CELL: (f32, f32) = (84.0, 96.0);

/// Scale the desktop icon cell and its surrounding spacing with its image.
#[must_use]
pub fn icon_scale(size: u32) -> f32 {
    size as f32 / 46.0
}

/// Keep text legible when the icon itself is very small.
#[must_use]
pub fn icon_label_font_size(size: u32) -> f32 {
    (12.0 * icon_scale(size)).max(9.0)
}

/// Keep category headings and their controls usable at the smallest icon size.
#[must_use]
pub fn category_scale(size: u32) -> f32 {
    icon_scale(size).max(0.75)
}

/// Keep category controls at least as large as their existing medium-size hit areas.
#[must_use]
pub fn category_hit_scale(size: u32) -> f32 {
    icon_scale(size).max(1.0)
}

/// Desktop icon cell size at the selected icon size.
#[must_use]
pub fn icon_cell(size: u32) -> (f32, f32) {
    let scale = icon_scale(size);
    (CELL.0 * scale, CELL.1 * scale)
}

/// A box grouping a category's items on the desktop.
pub struct Fence {
    pub rect: Rect,
    pub title: String,
    pub glyph: char,
    /// The category's key (see `DeskGroup::key`).
    pub key: &'static str,
    pub count: usize,
    /// Only the title shows.
    pub collapsed: bool,
    /// `glass`, `liquid`, `solid` or `none`.
    pub background: String,
    /// Kept in place: no dragging or sizing.
    pub locked: bool,
    /// Rolls up unless hovered.
    pub auto_hide: bool,
}

/// What the desktop draws under its widgets: the items, their category
/// boxes, a selection rectangle, and items being dragged (their indices
/// and how far they moved).
pub struct DeskExtras<'a> {
    pub icons: &'a [DeskIcon],
    pub fences: &'a [Fence],
    pub band: Option<Rect>,
    pub dragged: Option<(Vec<usize>, (f32, f32))>,
    /// The item under the pointer and how far its hover effect has come
    /// (0–1), and the one it left, fading out.
    pub hover: Option<(String, f32)>,
    pub hover_left: Option<(String, f32)>,
    /// While items are dragged: the free cells, the cells they will take,
    /// the category box under the pointer, and how far they have faded in.
    pub slots: &'a [Rect],
    pub targets: &'a [Rect],
    pub drop_fence: Option<&'a str>,
    pub drop_fade: f32,
    /// The theme's palette, the other mode's, and whether the theme is
    /// dark: text right on the wallpaper takes whichever reads there.
    pub palettes: (Palette, Palette, bool),
}

/// How long an icon's hover effect takes to come in or go.
pub const HOVER_TIME: std::time::Duration = std::time::Duration::from_millis(160);

/// One item of the Desktop folder as the desktop draws it.
pub struct DeskIcon {
    pub id: String,
    pub name: String,
    pub rect: Rect,
    pub selected: bool,
    /// A folder: drawn in the theme's colours when the user wants.
    pub folder: bool,
}

/// Grid widgets snap to while moved or resized, in logical pixels.
pub const GRID: f32 = 8.0;

/// What the desktop draws besides the widgets.
#[derive(Clone, Copy, Default)]
pub struct DeskView {
    /// The desktop is being edited.
    pub editing: bool,
    /// The note being written, if any.
    pub note: Option<usize>,
    /// This screen's number among the screens (0 = main).
    pub screen: u32,
    /// The caret blinks: shown this frame.
    pub caret: bool,
    /// The widget the editor's inspector shows.
    pub focus: Option<usize>,
    /// How far the inspector is scrolled.
    pub panel_scroll: f32,
    /// The inspector's open list, and how far it is scrolled.
    pub list: Option<DeskList>,
    pub list_scroll: f32,
    /// This screen shows no bar: widgets may use the bar's edge too, the
    /// way they already use the rest of the frame.
    pub no_bar: bool,
}

/// The key of an arrangement of screens: their logical sizes, main first.
#[must_use]
pub fn screens_key(sizes: &[(f32, f32)]) -> String {
    sizes
        .iter()
        .map(|(w, h)| format!("{}x{}", w.round() as i32, h.round() as i32))
        .collect::<Vec<_>>()
        .join("+")
}

/// The screen sizes a `screens_key` names.
#[must_use]
pub fn key_sizes(key: &str) -> Vec<(f32, f32)> {
    key.split('+')
        .filter_map(|size| {
            let (w, h) = size.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .collect()
}

/// `widgets` laid out for screens of sizes `from`, fitted to screens of
/// sizes `to`: those on a screen that is gone move to the main one, sizes
/// follow the screen's (never under the style's least), and each is moved
/// aside where it would cover another or leave its screen.
#[must_use]
pub fn fit_layout(widgets: &[Widget], from: &[(f32, f32)], to: &[(f32, f32)]) -> Vec<Widget> {
    let mut placed: Vec<Vec<Rect>> = vec![Vec::new(); to.len()];
    let mut out = Vec::with_capacity(widgets.len());
    for widget in widgets {
        let mut w = widget.clone();
        let target = if (w.screen as usize) < to.len() {
            w.screen as usize
        } else {
            0
        };
        let Some(&(tw, th)) = to.get(target) else {
            out.push(w);
            continue;
        };
        let (fw, fh) = from
            .get(w.screen as usize)
            .copied()
            .filter(|(fw, fh)| *fw > 0.0 && *fh > 0.0)
            .unwrap_or((tw, th));
        let ratio = (tw / fw).min(th / fh);
        let (mw, mh) = norbanner_config::widget_min_size(&w.kind, &w.style);
        w.width = (w.width * ratio).max(mw).min(tw * 0.9).max(1.0);
        w.height = (w.height * ratio).max(mh).min(th * 0.9).max(1.0);
        w.date_size *= ratio;
        w.screen = target as u32;
        let bounds = Rect::new(0.0, 0.0, tw, th);
        let want = rect_of(&w, bounds, bounds);
        let spot = free_spot(want, bounds, &placed[target]).unwrap_or(want);
        w.x = spot.x / tw;
        w.y = spot.y / th;
        placed[target].push(spot);
        out.push(w);
    }
    out
}

/// Where a widget sits on a screen of `bounds`.
/// Where a widget goes: its place is kept as a fraction of the whole
/// screen (`bounds`), and it is kept inside `safe`, the part of the screen
/// the bar and the frame leave free.
pub fn rect_of(widget: &Widget, bounds: Rect, safe: Rect) -> Rect {
    let w = widget.width.min(safe.w);
    let h = widget.height.min(safe.h);
    let x = (bounds.x + widget.x * bounds.w).clamp(safe.x, (safe.right() - w).max(safe.x));
    let y = (bounds.y + widget.y * bounds.h).clamp(safe.y, (safe.bottom() - h).max(safe.y));
    Rect::new(x, y, w, h)
}

/// The part of the screen `bounds` where widgets can go: without the bar,
/// on whichever edge it is, and the frame on the other edges, with a
/// little room to breathe. Worked out from the settings, so it holds
/// whether or not Windows keeps the reserved work area.
#[cfg(test)]
pub fn safe_area(config: &Config, t: &crate::tokens::Tokens, bounds: Rect) -> Rect {
    safe_area_with_bar(config, t, bounds, true)
}

/// Like [`safe_area`], for a screen that shows the bar (`has_bar`) or not:
/// without a bar every edge only keeps the frame's border free.
pub fn safe_area_with_bar(
    config: &Config,
    t: &crate::tokens::Tokens,
    bounds: Rect,
    has_bar: bool,
) -> Rect {
    let border = config.border.thickness;
    let bar = if has_bar && config.bar.persistent {
        super::bar::width(t.bar_inner, border, t.padding.small)
    } else {
        border
    };
    let edge = |side: Side| if config.bar.side == side { bar } else { border };
    let gap = t.padding.small;
    let (left, top) = (edge(Side::Left) + gap, edge(Side::Top) + gap);
    let (right, bottom) = (edge(Side::Right) + gap, edge(Side::Bottom) + gap);
    Rect::new(
        bounds.x + left,
        bounds.y + top,
        (bounds.w - left - right).max(1.0),
        (bounds.h - top - bottom).max(1.0),
    )
}

/// The theme colour a widget is drawn in, and the one on top of it.
fn accent(ui: &Ui, widget: &Widget) -> (Color, Color, Color) {
    let p = ui.pal;
    // A colour of the user's own: dark or light text on it, as it reads.
    if let Some(rgb) = norbanner_config::parse_hex(&widget.color) {
        let main = Color::from_u32(rgb);
        let on = if luma(main) > 0.55 {
            Color::rgba(0.08, 0.08, 0.1, 1.0)
        } else {
            Color::rgba(1.0, 1.0, 1.0, 1.0)
        };
        return (main, on, main.with_alpha(0.3));
    }
    match widget.color.as_str() {
        "secondary" => (p.secondary, p.on_secondary, p.secondary_container),
        "tertiary" => (p.tertiary, p.on_tertiary, p.tertiary_container),
        _ => (p.primary, p.on_primary, p.primary_container),
    }
}

/// Draws every widget of this screen and, while editing, the grid, the
/// handles and the toolbar. Returns where each widget went.
pub fn draw(
    ui: &mut Ui,
    bounds: Rect,
    widgets: &[Widget],
    view: DeskView,
    extras: DeskExtras,
) -> Vec<(usize, Rect)> {
    let mut placed = Vec::new();
    let safe = safe_area_with_bar(ui.config, ui.t, bounds, !view.no_bar);
    // Wallpaper Engine's wallpaper, when it runs, has priority: nothing is
    // drawn over it (its moving picture shows through).
    // Nor over the animated one, already painted.
    if ui.config.desktop.wallpaper && !ui.state.engine && !ui.state.live {
        wallpaper(ui, bounds);
    }
    let dragging = extras.dragged.is_some();
    for fence in extras.fences {
        draw_fence(ui, fence, bounds, extras.palettes);
        if dragging {
            // Every box takes items; the one under the pointer glows.
            let target = extras.drop_fence == Some(fence.key);
            let f = extras.drop_fade;
            let (glow, fill) = if target { (0.65, 0.16) } else { (0.22, 0.04) };
            let scale = category_scale(ui.config.desktop.icon_size_px());
            ui.p.glow(
                fence.rect,
                18.0 * scale,
                ui.pal.primary.with_alpha(glow * f),
                (if target { 16.0 } else { 8.0 }) * scale,
            );
            ui.p.rect(
                fence.rect,
                18.0 * scale,
                ui.pal.primary.with_alpha(fill * f),
            );
        }
    }
    drop_places(ui, extras.slots, extras.targets, extras.drop_fade);
    let desk_icons = extras.icons;
    let amount = |id: &str| {
        let ease = |t: f32| 1.0 - (1.0 - t).powi(3);
        match (&extras.hover, &extras.hover_left) {
            (Some((h, t)), _) if h == id => ease(*t),
            (_, Some((h, t))) if h == id => ease(*t),
            _ => 0.0,
        }
    };
    let (moving, shift) = extras.dragged.unwrap_or_default();
    let icon_scale_factor = icon_scale(ui.config.desktop.icon_size_px());
    // Items staying put first, then the dragged ones above them.
    for (i, icon) in desk_icons.iter().enumerate() {
        if !moving.contains(&i) {
            desk_icon(ui, icon, icon.rect, amount(&icon.id));
        }
    }
    for &i in &moving {
        let icon = &desk_icons[i];
        let moved = Rect::new(
            icon.rect.x + shift.0,
            icon.rect.y + shift.1,
            icon.rect.w,
            icon.rect.h,
        );
        // Held up: a little larger, a shadow under it, a soft glow.
        let (cx, cy) = moved.center();
        ui.p.glow(
            Rect::new(
                moved.x + 14.0 * icon_scale_factor,
                moved.y + 18.0 * icon_scale_factor,
                moved.w - 28.0 * icon_scale_factor,
                moved.h - 26.0 * icon_scale_factor,
            ),
            16.0 * icon_scale_factor,
            Color::rgba(0.0, 0.0, 0.0, 0.45),
            14.0 * icon_scale_factor,
        );
        ui.p.glow(
            moved.inset(10.0 * icon_scale_factor),
            16.0 * icon_scale_factor,
            ui.pal.primary.with_alpha(0.35),
            12.0 * icon_scale_factor,
        );
        ui.p.push_scale(1.1, cx, cy);
        desk_icon(ui, icon, moved, 0.0);
        ui.p.pop_transform();
    }
    if let Some(band) = extras.band {
        ui.p.rect(band, 4.0, ui.pal.primary.with_alpha(0.18));
        ui.p.rect(band.inset(-1.0), 5.0, ui.pal.primary.with_alpha(0.0));
        let edge = ui.pal.primary.with_alpha(0.7);
        ui.p.line((band.x, band.y), (band.right(), band.y), 1.0, edge);
        ui.p.line(
            (band.x, band.bottom()),
            (band.right(), band.bottom()),
            1.0,
            edge,
        );
        ui.p.line((band.x, band.y), (band.x, band.bottom()), 1.0, edge);
        ui.p.line(
            (band.right(), band.y),
            (band.right(), band.bottom()),
            1.0,
            edge,
        );
    }
    if view.editing {
        ui.p.rect(bounds, 0.0, Color::rgba(0.0, 0.0, 0.0, 0.3));
        grid(ui, bounds);
    }
    for (i, widget) in widgets.iter().enumerate() {
        if widget.screen != view.screen {
            continue;
        }
        let r = rect_of(widget, bounds, safe);
        placed.push((i, r));
        if view.editing && widget.in_depth() && ui.state.subject.is_some() {
            // Its piece of the subject is drawn as the wallpaper has it: so
            // is the rest of its place, not under the editor's shade.
            ui.p.clip(r);
            wallpaper(ui, bounds);
            ui.p.unclip();
        }
        let date = draw_one(ui, widget, i, r, bounds, view, extras.palettes);
        if view.editing {
            ui.hits
                .retain(|h| !matches!(&h.kind, crate::ui::HitKind::Click(Action::OpenPlayer)));
        }
        if view.editing {
            handles(ui, r, view.focus == Some(i));
        }
        // A clock's date apart from it is the same widget, elsewhere.
        if let Some(date) = date {
            placed.push((i, date));
            if view.editing {
                handles(ui, date, view.focus == Some(i));
            }
        }
    }
    if view.editing {
        let bar = toolbar(ui, bounds, safe, view.screen);
        if let Some(focus) = view.focus
            && let Some(widget) = widgets.get(focus).filter(|w| w.screen == view.screen)
        {
            let top = safe.y + 8.0;
            let area = Rect::new(safe.x, top, safe.w, (bar.y - 12.0 - top).max(1.0));
            let at = rect_of(widget, bounds, safe);
            super::inspector::draw(ui, bounds, area, focus, widget, at, view);
        }
    }
    placed
}

/// Draws one widget in `r`, turned in depth if it is. Returns where its
/// date went when it goes on its own.
fn draw_one(
    ui: &mut Ui,
    widget: &Widget,
    i: usize,
    r: Rect,
    bounds: Rect,
    view: DeskView,
    palettes: (Palette, Palette, bool),
) -> Option<Rect> {
    // Each widget in the palette that reads over what is behind it.
    let palette = palette_for(ui, widget, bounds, r, palettes);
    let mut w_ui = Ui {
        p: &mut *ui.p,
        pal: &palette,
        t: ui.t,
        config: ui.config,
        state: ui.state,
        hits: &mut *ui.hits,
        pointer: ui.pointer,
        pressed: ui.pressed,
        now: ui.now,
        layer: ui.layer,
    };
    // Turned in depth, while editing too: what is seen is what it is.
    // A clock in depth shows part of the wallpaper: it cannot turn.
    let tilt = if widget.in_depth() {
        None
    } else {
        w_ui.p.begin_tilt(r, widget.tilt, widget.tilt_y)
    };
    // Paper notes are their own card.
    let paper = (widget.kind == "notes" && matches!(widget.style.as_str(), "list" | "sticky"))
        // The drip card is its own melting shape.
        || (widget.kind == "music" && widget.style == "drip");
    if !paper {
        card(&mut w_ui, widget, r, bounds);
    }
    let inner = r.inset(w_ui.t.padding.large);
    match widget.kind.as_str() {
        "clock" => {
            let covered = if widget.free_date() {
                let mut dateless = widget.clone();
                dateless.set_part("date", false);
                clock(&mut w_ui, &dateless, inner, bounds)
            } else {
                clock(&mut w_ui, widget, inner, bounds)
            };
            if widget.in_depth() {
                crate::modules::clocks::subject_over(&mut w_ui, covered.unwrap_or(r), bounds);
            }
        }
        "music" => music(&mut w_ui, widget, r, inner),
        "lyrics" => lyrics(&mut w_ui, widget, r, inner),
        "calendar" => month(&mut w_ui, widget, inner),
        "notes" => notes(&mut w_ui, widget, r, inner, i, view),
        "system" => system(&mut w_ui, widget, inner),
        "claude" => claude(&mut w_ui, widget, inner),
        "visualizer" => visualizer(&mut w_ui, widget, inner),
        _ => {}
    }
    w_ui.p.end_tilt(tilt);
    widget.free_date().then(|| {
        let safe = safe_area_with_bar(w_ui.config, w_ui.t, bounds, !view.no_bar);
        let (ink, _, _) = accent(&w_ui, widget);
        crate::modules::clocks::draw_free_date(&mut w_ui, widget, r, bounds, safe, ink)
    })
}

/// Whether the widget moves all the time while a song plays, within its own
/// place.
pub fn moves_with_music(widget: &Widget) -> bool {
    match widget.kind.as_str() {
        "lyrics" | "visualizer" => true,
        "music" => matches!(
            widget.style.as_str(),
            "crystal" | "wave" | "vinyl" | "pill" | "spectrum" | "record" | "drip"
        ),
        _ => false,
    }
}

/// The widgets that move with the music among those `placed`: their index,
/// their place and how far what they draw reaches. None when something else
/// (`around`, another widget) is within that reach, as it would be wiped
/// with it.
pub fn moving(
    widgets: &[Widget],
    placed: &[(usize, Rect)],
    around: &[Rect],
    bounds: Rect,
) -> Vec<(usize, Rect, Rect)> {
    let touch = |a: &Rect, b: &Rect| {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    };
    let mut out = Vec::new();
    for &(i, r) in placed {
        let Some(widget) = widgets.get(i) else {
            return Vec::new();
        };
        if !moves_with_music(widget) {
            continue;
        }
        // Its shadow and light, and the side a turned one brings closer.
        let turned = widget.tilt.abs() >= 0.5 || widget.tilt_y.abs() >= 0.5;
        let by = if turned { r.w.max(r.h) * 0.3 } else { 0.0 } + 24.0;
        let (x, y) = ((r.x - by).max(bounds.x), (r.y - by).max(bounds.y));
        let reach = Rect::new(
            x.floor(),
            y.floor(),
            (r.right() + by).min(bounds.right()).ceil() - x.floor(),
            (r.bottom() + by).min(bounds.bottom()).ceil() - y.floor(),
        );
        if around.iter().any(|a| touch(a, &reach))
            || placed
                .iter()
                .any(|(j, other)| *j != i && touch(other, &reach))
            || out.iter().any(|(_, _, other)| touch(other, &reach))
        {
            return Vec::new();
        }
        out.push((i, r, reach));
    }
    out
}

/// `r` in physical pixels.
pub fn pixels(r: Rect, scale: f32) -> windows::Win32::Foundation::RECT {
    windows::Win32::Foundation::RECT {
        left: (r.x * scale).floor() as i32,
        top: (r.y * scale).floor() as i32,
        right: (r.right() * scale).ceil() as i32,
        bottom: (r.bottom() * scale).ceil() as i32,
    }
}

/// Draws again only `which` (from [`moving`]): what is under each, then it.
pub fn draw_moving(
    ui: &mut Ui,
    bounds: Rect,
    widgets: &[Widget],
    which: &[(usize, Rect, Rect)],
    palettes: (Palette, Palette, bool),
    view: DeskView,
) {
    for &(i, r, reach) in which {
        ui.p.wipe(reach);
        if ui.config.desktop.wallpaper && !ui.state.engine && !ui.state.live {
            ui.p.clip(reach);
            wallpaper(ui, bounds);
            ui.p.unclip();
        }
        if let Some(widget) = widgets.get(i) {
            draw_one(ui, widget, i, r, bounds, view, palettes);
        }
    }
}

/// How long a new wallpaper takes to show over the one before.
pub const WALLPAPER_FADE: std::time::Duration = std::time::Duration::from_millis(450);

/// The wallpaper over the whole screen, filled as Windows shows it.
pub fn wallpaper(ui: &mut Ui, bounds: Rect) {
    let key = |number: u32| state::image_key(&format!("desk-wallpaper:{number}"));
    let mut shown = 1.0;
    if let Some((number, image, since)) = &ui.state.wallpaper_before {
        let t = ui.now.saturating_duration_since(*since).as_secs_f32();
        let t = (t / WALLPAPER_FADE.as_secs_f32()).min(1.0);
        if t < 1.0 {
            ui.p.image(key(*number), image, bounds, 0.0);
            shown = t * t * (3.0 - 2.0 * t);
        }
    }
    match ui.state.wallpaper.clone() {
        Some((number, image)) => {
            ui.p.faded(shown, |p| p.image(key(number), &image, bounds, 0.0));
        }
        None => ui.p.rect(bounds, 0.0, ui.pal.surface_dim),
    }
}

/// A category box: frosted glass with the category's icon, name and count.
fn draw_fence(ui: &mut Ui, fence: &Fence, bounds: Rect, palettes: (Palette, Palette, bool)) {
    let p = *ui.pal;
    let r = fence.rect;
    let scale = category_scale(ui.config.desktop.icon_size_px());
    let hit_scale = category_hit_scale(ui.config.desktop.icon_size_px());
    let radius = 18.0 * scale;
    match fence.background.as_str() {
        "none" => {}
        _ if ui.p.glass.is_some() => liquid_glass(ui, r, radius, bounds),
        "liquid" => liquid_glass(ui, r, radius, bounds),
        "frosted" => {
            // The reference's Frosted Glass: the same glass, veiled by the
            // blurred picture.
            liquid_glass(ui, r, radius, bounds);
            if let Some((generation, image)) = still_backdrop(ui) {
                let key = state::image_key(&format!("desk-glass:{generation}"));
                ui.p.faded(0.9, |painter| {
                    painter.image_window(key, &image, bounds, r, radius)
                });
            }
        }
        "dark" => {
            // Frosted, darker (brightness -0.3), same blur.
            liquid_glass(ui, r, radius, bounds);
            if let Some((generation, image)) = still_backdrop(ui) {
                let key = state::image_key(&format!("desk-glass:{generation}"));
                ui.p.faded(0.9, |painter| {
                    painter.image_window(key, &image, bounds, r, radius)
                });
            }
            ui.p.rect(r, radius, Color::rgba(0.0, 0.0, 0.0, 0.3));
        }
        "solid" => ui.p.rect(r, radius, p.surface_container.fade(0.92)),
        _ => {
            match still_backdrop(ui) {
                Some((generation, image)) => {
                    let key = state::image_key(&format!("desk-glass:{generation}"));
                    ui.p.image_window(key, &image, bounds, r, radius);
                    ui.p.rect(r, radius, p.surface.with_alpha(0.42));
                }
                None => ui.p.rect(r, radius, p.surface.with_alpha(0.5)),
            }
            ui.p.rect_vgradient(
                r,
                radius,
                p.on_surface.with_alpha(0.06),
                p.on_surface.with_alpha(0.0),
            );
        }
    }
    // The corner sizes it: short diagonal lines, as on a widget. Nothing to
    // size while it is locked or rolls itself away.
    if !fence.collapsed && !fence.locked && !fence.auto_hide {
        let ink = p.on_surface.with_alpha(0.4);
        for step in 0..3 {
            let off = (5.0 + step as f32 * 5.0) * scale;
            ui.p.line(
                (r.right() - off, r.bottom() - 4.0 * scale),
                (r.right() - 4.0 * scale, r.bottom() - off),
                1.5 * scale,
                ink,
            );
        }
    }
    let head = Rect::new(
        r.x + 12.0 * scale,
        r.y + 4.0 * scale,
        r.w - 24.0 * scale,
        28.0 * scale,
    );
    ui.p.icon(
        fence.glyph,
        head.x + 9.0 * scale,
        head.y + head.h / 2.0,
        17.0 * scale,
        1.0,
        p.primary,
    );
    let style = TextStyle::new(13.0 * scale).weight(650.0);
    let count = fence.count.to_string();
    let (cw, _) = ui.p.measure(&count, style);
    // Readable over whatever the box shows: the dark or the light palette,
    // whichever stands out from the wallpaper under the title.
    let (theme_p, other_p, dark) = palettes;
    let (dark_p, light_p) = if dark {
        (theme_p, other_p)
    } else {
        (other_p, theme_p)
    };
    let moving = !crate::ui::still_wallpaper(ui.config, ui.state);
    let ink = if moving && fence.background == "none" {
        dark_p.on_surface
    } else if moving || fence.background == "solid" {
        // Over the theme's own colour, whole or as a veil.
        p.on_surface
    } else {
        match backdrop_luma(ui, bounds, head) {
            Some(l) if l < 0.55 => dark_p.on_surface,
            Some(_) => light_p.on_surface,
            None => p.on_surface,
        }
    };
    let soft = ink.with_alpha(0.75);
    // The fold arrow at the end of the title; the title is the handle
    // that moves the box.
    let arrow = (head.right() - 8.0 * scale, head.y + head.h / 2.0);
    let hovered = ui.hovered(Rect::new(
        r.right() - 30.0 * hit_scale,
        r.y,
        30.0 * hit_scale,
        34.0 * hit_scale,
    ));
    let turn = if fence.collapsed { 180.0 } else { 0.0 };
    ui.p.rotated(turn, arrow.0, arrow.1, |painter| {
        painter.icon(
            icons::EXPAND_LESS,
            arrow.0,
            arrow.1,
            18.0 * scale,
            0.0,
            if hovered { p.primary } else { soft },
        );
    });
    let head = Rect::new(head.x, head.y, head.w - 22.0 * scale, head.h);
    ui.p.text(
        &fence.title,
        Rect::new(
            head.x + 24.0 * scale,
            head.y,
            head.w - 24.0 * scale - cw - 8.0 * scale,
            head.h,
        ),
        style,
        ink,
    );
    ui.p.text(
        &count,
        Rect::new(head.right() - cw, head.y, cw, head.h),
        style.weight(500.0),
        soft,
    );
}

/// Where dragged items can land: a soft glass slot in every free cell, and
/// the cells they will take lit in the accent.
/// Seconds since the shell started, for animations that run on their own.
fn anim_time(now: Instant) -> f32 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    now.duration_since(*START.get_or_init(Instant::now))
        .as_secs_f32()
}

fn drop_places(ui: &mut Ui, slots: &[Rect], targets: &[Rect], fade: f32) {
    if fade <= 0.0 || (slots.is_empty() && targets.is_empty()) {
        return;
    }
    let p = *ui.pal;
    let Some((px, py)) = ui.pointer else {
        return;
    };
    // Cells light up around the pointer only, brighter the nearer they
    // are (and farther out than before), their edges glowing in a ripple
    // that runs outwards from it.
    const REACH: f32 = 400.0;
    let time = anim_time(ui.now);
    for slot in slots {
        let (cx, cy) = slot.center();
        let d = ((cx - px).powi(2) + (cy - py).powi(2)).sqrt();
        let near = (1.0 - d / REACH).clamp(0.0, 1.0);
        if near <= 0.0 {
            continue;
        }
        let near = near.powf(1.5) * fade;
        let ripple = 0.5 + 0.5 * (time * 7.0 - d / 42.0).sin();
        let r = slot.inset(7.0);
        ui.p.glow(
            r,
            16.0,
            p.primary.with_alpha((0.18 + 0.3 * ripple) * near),
            10.0,
        );
        ui.p.rect(r, 16.0, p.primary.with_alpha(0.13 * near));
        ui.p.outline(
            r,
            16.0,
            1.8,
            p.primary.with_alpha((0.45 + 0.55 * ripple) * near),
        );
    }
    // Where the items will land: lit, with a bright, breathing edge.
    let breath = 0.5 + 0.5 * (time * 5.0).sin();
    for target in targets {
        let r = target.inset(5.0);
        ui.p.glow(
            r,
            18.0,
            p.primary.with_alpha((0.6 + 0.3 * breath) * fade),
            22.0,
        );
        ui.p.rect(r, 18.0, p.primary.with_alpha(0.3 * fade));
        ui.p.outline(
            r,
            16.0,
            2.2,
            p.primary.with_alpha((0.75 + 0.25 * breath) * fade),
        );
    }
}

/// The outline through these corners, each rounded by its own radius.
fn rounded_shape(corners: &[(f32, f32, f32)]) -> Vec<(f32, f32)> {
    const STEPS: usize = 8;
    let n = corners.len();
    let mut points = Vec::with_capacity(n * (STEPS + 1));
    for (i, &(x, y, radius)) in corners.iter().enumerate() {
        // Where the curve leaves each side: never past its middle.
        let towards = |(ox, oy, _): (f32, f32, f32)| {
            let (dx, dy) = (ox - x, oy - y);
            let length = dx.hypot(dy).max(1.0e-3);
            let k = radius.min(length / 2.0) / length;
            (x + dx * k, y + dy * k)
        };
        let from = towards(corners[(i + n - 1) % n]);
        let to = towards(corners[(i + 1) % n]);
        for step in 0..=STEPS {
            let t = step as f32 / STEPS as f32;
            let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
            points.push((a * from.0 + b * x + c * to.0, a * from.1 + b * y + c * to.1));
        }
    }
    points
}

/// A folder drawn in the theme's colours: the back with its tab, a sheet
/// peeking out, and the front lit from the top; or all of it in clear glass.
fn themed_folder(ui: &mut Ui, r: Rect) {
    let p = *ui.pal;
    let r = r.inset(r.w * 0.06);
    let (w, h) = (r.w, r.h);
    let tab = Rect::new(r.x, r.y + h * 0.1, w * 0.46, h * 0.2);
    let back = Rect::new(r.x, r.y + h * 0.18, w, h * 0.72);
    let sheet = Rect::new(r.x + w * 0.1, r.y + h * 0.24, w * 0.8, h * 0.3);
    let front = Rect::new(r.x, r.y + h * 0.32, w, h * 0.6);
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    let edge = Rect::new(front.x + w * 0.08, front.y + 1.5, front.w - w * 0.16, 1.5);
    if !ui.config.desktop.glass_folders {
        ui.p.rect(tab, h * 0.07, p.primary_container);
        ui.p.rect(back, h * 0.1, p.primary_container);
        ui.p.rect(sheet, h * 0.05, p.on_primary_container.with_alpha(0.55));
        ui.p.glow(front, h * 0.1, Color::rgba(0.0, 0.0, 0.0, 0.25), 4.0);
        ui.p.rect_gradient(front, h * 0.1, p.primary, p.tertiary);
        ui.p.rect(edge, 0.75, white(0.35));
        return;
    }
    // Clear glass, like the glass clock: what is behind shows through, the
    // wallpaper moving or not, and the edges catch the light.
    let tab = (r.x + w * 0.40, r.x + w * 0.50);
    let (top, lid, floor) = (r.y + h * 0.10, r.y + h * 0.21, r.y + h * 0.90);
    let round = h * 0.09;
    let whole = Rect::new(r.x, top, w, floor - top);
    let back = rounded_shape(&[
        (r.x, top, round),
        (tab.0, top, round * 0.7),
        (tab.1, lid, round * 0.7),
        (r.right(), lid, round),
        (r.right(), floor, round),
        (r.x, floor, round),
    ]);
    ui.p.shape_glass(
        &back,
        whole,
        (p.primary.with_alpha(0.50), p.primary.with_alpha(0.16)),
    );
    // The sheet: crisp where it peeks out, lost in the frost of the front.
    let sheet = Rect::new(r.x + w * 0.11, r.y + h * 0.27, w * 0.78, h * 0.36);
    ui.p.rect_vgradient(sheet, h * 0.04, white(0.95), white(0.0));
    // The front, a little wider at its top as if it leaned out.
    let face = Rect::new(r.x, r.y + h * 0.37, w, h * 0.55);
    let lean = w * 0.025;
    let front = rounded_shape(&[
        (face.x - lean, face.y, round),
        (face.right() + lean, face.y, round),
        (face.right(), face.bottom(), round),
        (face.x, face.bottom(), round),
    ]);
    ui.p.shape_glass(
        &front,
        face,
        (
            white(0.34).mix(p.primary.with_alpha(0.5), 0.45),
            p.primary.with_alpha(0.22),
        ),
    );
}

/// An item of the Desktop folder: its icon and name, highlighted when
/// selected, and the hover effect chosen in the settings (`amount` 0–1).
fn desk_icon(ui: &mut Ui, icon: &DeskIcon, r: Rect, amount: f32) {
    let p = *ui.pal;
    let effect = ui.config.desktop.hover_effect.as_str();
    let scale = icon_scale(ui.config.desktop.icon_size_px());
    if icon.selected {
        ui.p.rect(
            r.inset(2.0 * scale),
            10.0 * scale,
            p.primary.with_alpha(0.35),
        );
    }
    let a = amount.clamp(0.0, 1.0);
    let (grow, rise) = match effect {
        "lift" => (0.12 * a, -5.0 * scale * a),
        "tile" => (0.05 * a, 0.0),
        _ => (0.0, 0.0),
    };
    if a > 0.0 {
        match effect {
            "tile" => {
                let tile = r.inset(3.0 * scale);
                ui.p.rect(tile, 14.0 * scale, p.surface_container_high.fade(0.55 * a));
                ui.p.rect_vgradient(
                    tile,
                    14.0 * scale,
                    p.on_surface.with_alpha(0.12 * a),
                    p.on_surface.with_alpha(0.0),
                );
            }
            "none" if !icon.selected => ui.p.rect(
                r.inset(2.0 * scale),
                10.0 * scale,
                p.on_surface.with_alpha(0.14 * a),
            ),
            _ => {}
        }
    }
    let side = ui.config.desktop.icon_size_px() as f32 * (1.0 + grow);
    let image_rect = Rect::new(
        r.x + (r.w - side) / 2.0,
        r.y + 6.0 * scale + rise - (side - ui.config.desktop.icon_size_px() as f32) / 2.0,
        side,
        side,
    );
    if a > 0.0 {
        match effect {
            "lift" => {
                // A shadow that stays on the desk as the icon rises.
                let shadow = Rect::new(
                    image_rect.x + 6.0 * scale,
                    r.y + 6.0 * scale + side - 6.0 * scale,
                    image_rect.w - 12.0 * scale,
                    8.0 * scale,
                );
                ui.p.glow(
                    shadow,
                    4.0 * scale,
                    Color::rgba(0.0, 0.0, 0.0, 0.45 * a),
                    8.0 * scale,
                );
            }
            "glow" => {
                ui.p.glow(
                    image_rect.inset(4.0 * scale),
                    side / 2.0,
                    p.primary.with_alpha(0.7 * a),
                    16.0 * scale * a,
                );
            }
            _ => {}
        }
    }
    if icon.folder && ui.config.desktop.themed_folders {
        themed_folder(ui, image_rect);
    } else {
        match ui.state.icons.get(&icon.id) {
            Some(image) => {
                ui.p.image_fit(state::image_key(&icon.id), &image, image_rect)
            }
            None => ui.p.rect(
                image_rect.inset(6.0 * scale),
                8.0 * scale,
                p.surface_container_high,
            ),
        }
    }
    let label = Rect::new(
        r.x + 2.0 * scale,
        image_rect.bottom() + 2.0 * scale,
        r.w - 4.0 * scale,
        r.bottom() - image_rect.bottom() - 4.0 * scale,
    );
    let style = TextStyle::new(icon_label_font_size(ui.config.desktop.icon_size_px()))
        .weight(500.0)
        .center()
        .wrap();
    // A soft shadow keeps names readable on any wallpaper.
    let shadow = Color::rgba(0.0, 0.0, 0.0, 0.75);
    ui.p.text(
        &icon.name,
        Rect::new(label.x + scale, label.y + scale, label.w, label.h),
        style,
        shadow,
    );
    ui.p.text(&icon.name, label, style, Color::rgba(1.0, 1.0, 1.0, 1.0));
}

/// The card behind a widget: frosted wallpaper, a solid surface, or none.
fn card(ui: &mut Ui, widget: &Widget, r: Rect, bounds: Rect) {
    let radius = ui.t.rounding.extra_large;
    let p = *ui.pal;
    match widget.background.as_str() {
        "none" => {}
        // The theme's own glass takes every card.
        _ if ui.p.glass.is_some() => liquid_glass(ui, r, radius, bounds),
        "liquid" => liquid_glass(ui, r, radius, bounds),
        "solid" => ui.p.rect(r, radius, p.surface_container.fade(0.92)),
        _ => {
            match still_backdrop(ui) {
                Some((generation, image)) => {
                    let key = state::image_key(&format!("desk-glass:{generation}"));
                    ui.p.image_window(key, &image, bounds, r, radius);
                    ui.p.rect(r, radius, p.surface.with_alpha(0.45));
                }
                None => ui.p.rect(r, radius, p.surface.with_alpha(0.5)),
            }
            ui.p.rect(r, radius, p.on_surface.with_alpha(0.03));
        }
    }
}

/// The blurred wallpaper for the frosted cards; `None` while the wallpaper
/// moves (Wallpaper Engine, a video): a still picture of it, or of the one
/// under it, would show behind the card as a second wallpaper.
fn still_backdrop(ui: &Ui) -> Option<(u32, std::sync::Arc<norbanner_shell::icons::IconImage>)> {
    crate::ui::still_wallpaper(ui.config, ui.state)
        .then(|| ui.state.backdrop.clone())
        .flatten()
}

/// Liquid glass: the wallpaper seen through the card slightly magnified,
/// as through a lens, a little frost, light caught along the top edge and
/// rim, a shade at the bottom and a shadow under it.
pub(super) fn liquid_glass(ui: &mut Ui, r: Rect, radius: f32, bounds: Rect) {
    if ui.p.lens(r, radius) {
        return;
    }
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    let black = |a: f32| Color::rgba(0.0, 0.0, 0.0, a);
    ui.p.glow(
        Rect::new(r.x + 6.0, r.y + 10.0, r.w - 12.0, r.h - 6.0),
        radius,
        black(0.3),
        14.0,
    );
    // The wallpaper behind, magnified about the card's middle.
    let (cx, cy) = r.center();
    let zoom = 1.07;
    let lens = Rect::new(
        cx - (cx - bounds.x) * zoom,
        cy - (cy - bounds.y) * zoom,
        bounds.w * zoom,
        bounds.h * zoom,
    );
    // What is behind, as fresh as it gets: the sharp picture when there is
    // one (with a screen sample it is the capture itself, so it matches the
    // screen), the blurred copy as the fallback.
    let live = if !crate::ui::still_wallpaper(ui.config, ui.state) {
        None
    } else if let Some((g, i)) = ui.state.wallpaper.clone() {
        Some((false, g, i))
    } else {
        still_backdrop(ui).map(|(g, i)| (true, g, i))
    };
    match live {
        Some((true, generation, image)) => {
            // Only the blurred picture exists: it is the whole card.
            let key = state::image_key(&format!("desk-glass:{generation}"));
            ui.p.image_window(key, &image, bounds, r, radius);
        }
        Some((false, generation, image)) => {
            let key = state::image_key(&format!("desk-wallpaper:{generation}"));
            // Magnified about the card's middle. The bevel's extra bend at
            // the rim would need a real shader; one clean lens beats a
            // rim band that does not line up with the middle.
            ui.p.image_window(key, &image, lens, r, radius);
        }
        // A moving wallpaper shows through live, under a veil of the theme's
        // colour so the words on it read.
        None => ui.p.rect(r, radius, ui.pal.surface.with_alpha(0.3)),
    }
    // A little frost and the glass's own faint tint: the least of it, so the
    // refracted picture stays the star.
    if let Some((generation, image)) = still_backdrop(ui) {
        let key = state::image_key(&format!("desk-glass:{generation}"));
        ui.p.faded(0.07, |painter| {
            painter.image_window(key, &image, bounds, r, radius)
        });
    }
    ui.p.rect(r, radius, white(0.04));
    // Light caught on the top and a shade towards the bottom.
    ui.p.rect_vgradient(
        Rect::new(r.x, r.y, r.w, r.h * 0.45),
        radius,
        white(0.22),
        white(0.0),
    );
    ui.p.rect_vgradient(
        Rect::new(r.x, r.bottom() - r.h * 0.3, r.w, r.h * 0.3),
        radius,
        black(0.0),
        black(0.14),
    );
    // The rim, split like a prism: warm outside, cool inside, with a darker
    // line under them for thickness.
    ui.p.outline(
        r.inset(0.5),
        radius,
        1.3,
        Color::rgba(1.0, 0.62, 0.45, 0.42),
    );
    ui.p.outline(
        r.inset(1.6),
        radius - 1.1,
        0.9,
        Color::rgba(0.55, 0.78, 1.0, 0.45),
    );
    ui.p.outline(r.inset(2.6), radius - 2.0, 1.0, black(0.12));
    // A sheen along the top-left edge, brightest at the corner.
    ui.p.rect_gradient(
        Rect::new(r.x + radius * 0.6, r.y + 2.0, r.w * 0.5, 2.0),
        1.0,
        white(0.85),
        white(0.0),
    );
    ui.p.glow(
        Rect::new(r.x + 2.0, r.y + 2.0, r.w * 0.3, r.h * 0.15),
        radius * 0.4,
        white(0.10),
        16.0,
    );
}

// ---- clock ---------------------------------------------------------------

/// Draws a clock. Returns the only part of it the wallpaper's subject may
/// cover, when that is not all of it.
fn clock(ui: &mut Ui, widget: &Widget, r: Rect, bounds: Rect) -> Option<Rect> {
    let c = ui.state.clock;
    let twelve = ui.config.services.use_twelve_hour_clock;
    let (main, _, _) = accent(ui, widget);
    let p = *ui.pal;
    if widget.style == "huge" {
        return Some(crate::modules::clocks::huge(ui, widget, r, main));
    }
    if widget.style == "liquid" {
        crate::modules::clocks::liquid(ui, widget, r, bounds);
        return None;
    }
    if crate::modules::clocks::draw(ui, widget, r, main) {
        return None;
    }
    match widget.style.as_str() {
        "analog" => {
            let radius = r.w.min(r.h) / 2.0;
            let (cx, cy) = r.center();
            ui.p.circle(cx, cy, radius, p.surface_container_high.fade(0.6));
            for i in 0..60 {
                let angle = i as f32 / 60.0 * TAU;
                let major = i % 5 == 0;
                let (outer, inner) = (radius * 0.92, radius * if major { 0.8 } else { 0.86 });
                let at = |len: f32| (cx + angle.sin() * len, cy - angle.cos() * len);
                let colour = if major { p.on_surface } else { p.outline };
                ui.p.line(at(inner), at(outer), if major { 2.5 } else { 1.0 }, colour);
            }
            let seconds = c.second as f32;
            let minutes = c.minute as f32 + seconds / 60.0;
            let hours = (c.hour % 12) as f32 + minutes / 60.0;
            let hand = |ui: &mut Ui, turn: f32, len: f32, width: f32, colour: Color| {
                let angle = turn * TAU;
                let tip = (cx + angle.sin() * len, cy - angle.cos() * len);
                let tail = (cx - angle.sin() * len * 0.12, cy + angle.cos() * len * 0.12);
                ui.p.line(tail, tip, width, colour);
            };
            hand(ui, hours / 12.0, radius * 0.5, radius * 0.07, p.on_surface);
            hand(
                ui,
                minutes / 60.0,
                radius * 0.75,
                radius * 0.05,
                p.on_surface,
            );
            if widget.shows("seconds") {
                hand(ui, seconds / 60.0, radius * 0.82, radius * 0.02, main);
            }
            ui.p.circle(cx, cy, radius * 0.06, main);
        }
        "stacked" => {
            let line = (r.h / 2.3).min(r.w / 1.6);
            let style = TextStyle::new(line * 0.95)
                .weight(700.0)
                .center()
                .face(&widget.font);
            let top = r.y + (r.h - line * 2.0 - line * 0.3) / 2.0;
            ui.p.text_gradient(
                &c.hour_text(twelve),
                Rect::new(r.x, top, r.w, line),
                style,
                main,
                p.secondary,
            );
            ui.p.text(
                &format!("{:02}", c.minute),
                Rect::new(r.x, top + line, r.w, line),
                style,
                p.on_surface,
            );
            if widget.shows("date") {
                // In the hour's gradient, like the time.
                ui.p.text_gradient(
                    &capitalize(&format_date(c.year, c.month, c.day, "dddd d")),
                    Rect::new(r.x, top + line * 2.0, r.w, line * 0.3),
                    TextStyle::new(line * 0.2).weight(700.0).center(),
                    main,
                    p.secondary,
                );
            }
        }
        _ => {
            let seconds = widget.shows("seconds");
            let size = (r.h * 0.55).min(r.w / if seconds { 4.6 } else { 3.2 });
            let time = if seconds {
                format!("{}:{:02}:{:02}", c.hour_text(twelve), c.minute, c.second)
            } else {
                format!("{}:{:02}", c.hour_text(twelve), c.minute)
            };
            let date = format_date(c.year, c.month, c.day, "dddd, d MMMM");
            let date_h = if widget.shows("date") {
                size * 0.32
            } else {
                0.0
            };
            let top = r.y + (r.h - size * 1.15 - date_h * 1.4) / 2.0;
            ui.p.text_gradient(
                &time,
                Rect::new(r.x, top, r.w, size * 1.15),
                TextStyle::new(size)
                    .weight(650.0)
                    .center()
                    .face(&widget.font),
                main,
                p.secondary,
            );
            if date_h > 0.0 {
                // In the time's gradient.
                ui.p.text_gradient(
                    &capitalize(&date),
                    Rect::new(r.x, top + size * 1.15, r.w, date_h * 1.4),
                    TextStyle::new(date_h).weight(650.0).center(),
                    main,
                    p.secondary,
                );
            }
        }
    }
    None
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

// ---- music ---------------------------------------------------------------

fn format_time(seconds: f32) -> String {
    let total = seconds.max(0.0) as u32;
    format!("{}:{:02}", total / 60, total % 60)
}

/// The size of a widget's times: the theme's small text at a usual width,
/// shrinking and growing with the room they have (`width`), so a small
/// player does not get big numbers.
fn time_size(ui: &Ui, width: f32) -> f32 {
    ui.t.font.smaller * (width / 300.0).clamp(0.65, 1.3)
}

/// A compact player: the cover beside the names, the song as a row of bars
/// and the controls under them, in `r`. For panels outside the desktop
/// widgets (an app's window list).
pub fn player_card(ui: &mut Ui, track: &crate::media::Track, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, on_main) = (p.primary, p.on_primary);
    let track = Some(track);
    let (title, artist) = title_and_artist(track);
    let playing = track.is_some_and(|t| t.playing);
    let side = r.h.min(r.w * 0.38);
    let cover = Rect::new(r.x, r.y + (r.h - side) / 2.0, side, side);
    ui.p.glow(
        cover,
        t.rounding.medium,
        Color::rgba(0.0, 0.0, 0.0, 0.3),
        6.0,
    );
    cover_art(ui, track, cover, t.rounding.medium, main);
    let x = cover.right() + t.spacing.large;
    let w = r.right() - x;
    // Each part a share of the card's height, so the bars always have room
    // whatever the screen's scale.
    let title_h = r.h * 0.2;
    ui.p.text(
        &title,
        Rect::new(x, r.y, w, title_h),
        TextStyle::new(title_h * 0.78).weight(750.0),
        p.on_surface,
    );
    let artist_h = r.h * 0.16;
    ui.p.text(
        &artist,
        Rect::new(x, r.y + title_h, w, artist_h),
        TextStyle::new(artist_h * 0.78).weight(500.0),
        p.on_surface_variant,
    );
    let bars = Rect::new(x, r.y + r.h * 0.4, w, r.h * 0.28);
    spectrum_bars(ui, track, bars, main, playing);
    let controls_h = r.h * 0.3;
    let row = Rect::new(x, r.bottom() - controls_h, w, controls_h);
    trio(ui, track, row, main, on_main, p.on_surface);
}

fn music(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect) {
    match widget.style.as_str() {
        "wave" => music_wave(ui, widget, card, r),
        "vinyl" => music_vinyl(ui, widget, card, r),
        "poster" => music_poster(ui, widget, card, r),
        "pill" => music_pill(ui, widget, r),
        "spectrum" => music_spectrum(ui, widget, card, r),
        "record" => music_record(ui, widget, card, r),
        "front" => music_front(ui, widget, card, r),
        "drip" => music_drip(ui, widget, card),
        _ => music_glass(ui, widget, card, r),
    }
}

/// The cover, rounded, or the theme's colour with a note when there is
/// none.
fn cover_art(
    ui: &mut Ui,
    track: Option<&crate::media::Track>,
    rect: Rect,
    radius: f32,
    main: Color,
) {
    // A click on the cover brings the player forward.
    if track.is_some() {
        ui.click(rect, Action::OpenPlayer);
    }
    match track.and_then(|t| t.artwork.clone()) {
        Some(art) => ui.p.image(art_key(track), &art, rect, radius),
        None => {
            ui.p.rect(rect, radius, main.with_alpha(0.85));
            let (cx, cy) = rect.center();
            ui.p.icon(
                icons::MUSIC_NOTE,
                cx,
                cy,
                rect.w.min(rect.h) * 0.42,
                1.0,
                ui.pal.on_primary,
            );
        }
    }
}

/// A thin progress bar with the times beside or under it.
fn progress_line(
    ui: &mut Ui,
    widget: &Widget,
    track: Option<&crate::media::Track>,
    r: Rect,
    main: Color,
) -> f32 {
    let t = *ui.t;
    let p = *ui.pal;
    let mut used = 0.0;
    let (position, duration) = position_of(track);
    if widget.shows("progress") {
        let bar = Rect::new(r.x, r.y, r.w, 4.0);
        ui.p.rect(bar, 2.0, p.on_surface.with_alpha(0.15));
        let done = if duration > 0.0 {
            (position / duration).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if done > 0.0 {
            ui.p.rect_gradient(
                Rect::new(bar.x, bar.y, (bar.w * done).max(4.0), 4.0),
                2.0,
                main,
                p.secondary,
            );
        }
        used += 4.0 + t.spacing.small;
    }
    if widget.shows("time") && duration > 0.0 {
        let size = time_size(ui, r.w);
        let h = size * 1.4;
        let style = TextStyle::new(size);
        let y = r.y + used;
        ui.p.text(
            &format_time(position),
            Rect::new(r.x, y, r.w / 2.0, h),
            style,
            p.on_surface_variant,
        );
        let total = format_time(duration);
        let (tw, _) = ui.p.measure(&total, style);
        ui.p.text(
            &total,
            Rect::new(r.right() - tw, y, tw, h),
            style,
            p.on_surface_variant,
        );
        used += h;
    }
    used
}

/// Vinyl: the cover with a record peeking out behind it, turning slowly
/// while the song plays; the names, a thin bar and the controls beside.
fn music_vinyl(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, _, _) = accent(ui, widget);
    let track = ui.state.media.clone();
    let track = track.as_ref();
    ambient_wash(ui, widget, card, 0.55);
    let side = r.h.min(r.w * 0.42);
    let cover = Rect::new(r.x, r.y + (r.h - side) / 2.0, side, side);
    // The record: grooves, a sheen, and the cover as its label, turned
    // with the song (a few degrees a second).
    let radius = side * 0.48;
    let (dcx, dcy) = (cover.x + side * 0.62, cover.y + side / 2.0);
    let (position, _) = position_of(track);
    let turn = position * 40.0;
    ui.p.circle(dcx, dcy, radius, Color::rgba(0.06, 0.06, 0.07, 1.0));
    for k in 1..7 {
        let g = radius * (0.42 + k as f32 * 0.085);
        ui.p.arc(dcx, dcy, g, 0.0, TAU, 0.8, Color::rgba(1.0, 1.0, 1.0, 0.05));
    }
    ui.p.rotated(turn, dcx, dcy, |painter| {
        painter.arc(
            dcx,
            dcy,
            radius * 0.8,
            -0.5,
            0.9,
            radius * 0.12,
            Color::rgba(1.0, 1.0, 1.0, 0.07),
        );
        painter.arc(
            dcx,
            dcy,
            radius * 0.8,
            PI - 0.5,
            0.9,
            radius * 0.12,
            Color::rgba(1.0, 1.0, 1.0, 0.07),
        );
    });
    let label = Rect::new(
        dcx - radius * 0.36,
        dcy - radius * 0.36,
        radius * 0.72,
        radius * 0.72,
    );
    ui.p.rotated(turn, dcx, dcy, |painter| {
        if let Some(art) = track.and_then(|t| t.artwork.clone()) {
            painter.image(art_key(track), &art, label, label.w / 2.0);
        } else {
            painter.circle(dcx, dcy, label.w / 2.0, main);
        }
    });
    ui.p.circle(dcx, dcy, radius * 0.05, p.surface);
    // The sleeve in front.
    ui.p.glow(
        cover,
        t.rounding.medium,
        Color::rgba(0.0, 0.0, 0.0, 0.5),
        10.0,
    );
    cover_art(ui, track, cover, t.rounding.medium, main);
    // Names, bar and controls.
    let x = dcx + radius + t.spacing.large;
    let w = r.right() - x;
    let (title, artist) = title_and_artist(track);
    let controls_h = if widget.shows("controls") {
        (r.h * 0.3).clamp(28.0, 42.0)
    } else {
        0.0
    };
    let line = t.font.large * 1.35;
    let mut y = r.y + (r.h * 0.08).min(8.0);
    if widget.shows("title") {
        ui.p.text(
            &title,
            Rect::new(x, y, w, line),
            TextStyle::new(t.font.large).weight(700.0),
            p.on_surface,
        );
        y += line;
    }
    if widget.shows("artist") {
        ui.p.text(
            &artist,
            Rect::new(x, y, w, line * 0.8),
            TextStyle::new(t.font.normal).weight(500.0),
            main,
        );
        y += line * 0.8;
    }
    y += t.spacing.small;
    let room = r.bottom() - controls_h - y;
    if room > 4.0 {
        progress_line(ui, widget, track, Rect::new(x, y, w, room), main);
    }
    if controls_h > 0.0 {
        let row = Rect::new(x, r.bottom() - controls_h, w, controls_h);
        transport(ui, track, row, main, main, p.on_primary);
    }
}

/// Poster: the cover large on top fading into the card, then the names,
/// the times and the controls; side by side when the widget is wide.
fn music_poster(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, _, _) = accent(ui, widget);
    let track = ui.state.media.clone();
    let track = track.as_ref();
    let (title, artist) = title_and_artist(track);
    let controls_h = if widget.shows("controls") {
        (r.w * 0.13).clamp(30.0, 46.0)
    } else {
        0.0
    };
    let wide = r.w > r.h * 1.25;
    let (art_rect, text_rect) = if wide {
        let side = card.h;
        (
            Rect::new(card.x, card.y, side, side),
            Rect::new(
                card.x + side + t.spacing.large,
                r.y,
                r.right() - card.x - side - t.spacing.large,
                r.h,
            ),
        )
    } else {
        let h = (card.h * 0.55).min(card.w);
        (
            Rect::new(card.x, card.y, card.w, h),
            Rect::new(
                r.x,
                card.y + h + t.spacing.small,
                r.w,
                r.bottom() - card.y - h - t.spacing.small,
            ),
        )
    };
    let radius = t.rounding.extra_large;
    // The cover fills its part of the card and melts into it.
    // The cover fills its part of the card; its corners round only where
    // the card's do (the clip cuts the rest square).
    ui.p.clip(art_rect);
    let full = if wide {
        Rect::new(
            art_rect.x - 1.0,
            art_rect.y - 1.0,
            art_rect.w + radius,
            art_rect.h + 2.0,
        )
    } else {
        Rect::new(
            art_rect.x - 1.0,
            art_rect.y - 1.0,
            art_rect.w + 2.0,
            art_rect.h + radius,
        )
    };
    cover_art(ui, track, full, radius, main);
    ui.p.unclip();
    // A soft shade deepens the cover's foot, so it settles into the card.
    if !wide {
        let foot = Rect::new(
            art_rect.x,
            art_rect.bottom() - art_rect.h * 0.35,
            art_rect.w,
            art_rect.h * 0.35,
        );
        ui.p.rect_vgradient(
            foot,
            0.0,
            Color::rgba(0.0, 0.0, 0.0, 0.0),
            Color::rgba(0.0, 0.0, 0.0, 0.28),
        );
    }
    let mut y = text_rect.y;
    let line = t.font.large * 1.4;
    if widget.shows("title") {
        ui.p.text(
            &title,
            Rect::new(text_rect.x, y, text_rect.w, line),
            TextStyle::new(t.font.large * 1.1).weight(750.0),
            p.on_surface,
        );
        y += line;
    }
    if widget.shows("artist") {
        ui.p.text(
            &artist,
            Rect::new(text_rect.x, y, text_rect.w, line * 0.8),
            TextStyle::new(t.font.normal).weight(500.0),
            main,
        );
        y += line * 0.8;
    }
    y += t.spacing.small;
    let room = text_rect.bottom() - controls_h - y;
    if room > 4.0 {
        progress_line(
            ui,
            widget,
            track,
            Rect::new(text_rect.x, y, text_rect.w, room),
            main,
        );
    }
    if controls_h > 0.0 {
        let row = Rect::new(
            text_rect.x,
            text_rect.bottom() - controls_h,
            text_rect.w,
            controls_h,
        );
        transport(ui, track, row, main, main, p.on_primary);
    }
}

/// Pill: small and round: the cover turning in a circle, the names, and
/// play with the song's progress as a ring around it.
fn music_pill(ui: &mut Ui, widget: &Widget, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, on_main, _) = accent(ui, widget);
    let track = ui.state.media.clone();
    let track = track.as_ref();
    let (title, artist) = title_and_artist(track);
    let playing = track.is_some_and(|t| t.playing);
    let side = r.h.min(64.0);
    let (ccx, ccy) = (r.x + side / 2.0, r.y + r.h / 2.0);
    let (position, duration) = position_of(track);
    // The cover, round, turning slowly.
    if track.is_some() {
        ui.click(
            Rect::new(ccx - side / 2.0, ccy - side / 2.0, side, side),
            Action::OpenPlayer,
        );
    }
    ui.p.rotated(position * 40.0, ccx, ccy, |painter| {
        let rect = Rect::new(ccx - side / 2.0, ccy - side / 2.0, side, side);
        match track.and_then(|t| t.artwork.clone()) {
            Some(art) => painter.image(art_key(track), &art, rect, side / 2.0),
            None => painter.circle(ccx, ccy, side / 2.0, main),
        }
    });
    ui.p.circle(ccx, ccy, side * 0.08, p.surface);
    // Play, with a ring of the song's progress.
    let play = side * 0.78;
    let pcx = r.right() - play / 2.0;
    let ring = play / 2.0 + 4.0;
    ui.p.arc(pcx, ccy, ring, 0.0, TAU, 3.0, p.on_surface.with_alpha(0.14));
    if duration > 0.0 && widget.shows("progress") {
        ui.p.arc(
            pcx,
            ccy,
            ring,
            0.0,
            TAU * (position / duration).clamp(0.0, 1.0),
            3.0,
            main,
        );
    }
    let play_rect = Rect::new(pcx - play / 2.0, ccy - play / 2.0, play, play);
    if track.is_some_and(|t| t.toggle) {
        ui.icon_button(
            play_rect,
            if playing {
                icons::PAUSE
            } else {
                icons::PLAY_ARROW
            },
            play * 0.5,
            1.0,
            Some(main),
            on_main,
            Action::Media(Control::PlayPause),
        );
    }
    // Next, when there is room.
    let mut right = pcx - ring - 6.0;
    let small = play * 0.6;
    if widget.shows("controls") && r.w > 300.0 && track.is_some_and(|t| t.next) {
        let b = Rect::new(right - small, ccy - small / 2.0, small, small);
        ui.icon_button(
            b,
            icons::SKIP_NEXT,
            small * 0.75,
            1.0,
            None,
            p.on_surface,
            Action::Media(Control::Next),
        );
        right = b.x - 4.0;
    }
    let x = r.x + side + t.spacing.large;
    let w = (right - x).max(0.0);
    let line = t.font.normal * 1.5;
    ui.p.text(
        &title,
        Rect::new(x, ccy - line, w, line),
        TextStyle::new(t.font.normal * 1.08).weight(700.0),
        p.on_surface,
    );
    ui.p.text(
        &artist,
        Rect::new(x, ccy, w, line * 0.9),
        TextStyle::new(t.font.smaller).weight(500.0),
        main,
    );
}

/// Previous, play and next, centred in `row`: play filled in `main`, the
/// others in `side_ink`.
fn trio(
    ui: &mut Ui,
    track: Option<&crate::media::Track>,
    row: Rect,
    main: Color,
    ink: Color,
    side_ink: Color,
) {
    let size = row.h;
    let small = size * 0.72;
    let (cx, cy) = row.center();
    let step = (size * 1.5).min(row.w / 3.0);
    let playing = track.is_some_and(|t| t.playing);
    let play = Rect::new(cx - size / 2.0, cy - size / 2.0, size, size);
    if track.is_some_and(|t| t.toggle) {
        ui.p.glow(play, size / 2.0, main.with_alpha(0.4), 8.0);
        ui.icon_button(
            play,
            if playing {
                icons::PAUSE
            } else {
                icons::PLAY_ARROW
            },
            size * 0.55,
            1.0,
            Some(main),
            ink,
            Action::Media(Control::PlayPause),
        );
    } else {
        ui.p.icon(
            icons::PLAY_ARROW,
            cx,
            cy,
            size * 0.55,
            1.0,
            side_ink.with_alpha(0.4),
        );
    }
    for (dx, glyph, control, enabled) in [
        (
            -step,
            icons::SKIP_PREVIOUS,
            Control::Previous,
            track.is_some_and(|t| t.previous),
        ),
        (
            step,
            icons::SKIP_NEXT,
            Control::Next,
            track.is_some_and(|t| t.next),
        ),
    ] {
        let b = Rect::new(cx + dx - small / 2.0, cy - small / 2.0, small, small);
        if enabled {
            ui.icon_button(
                b,
                glyph,
                small * 0.75,
                1.0,
                None,
                side_ink,
                Action::Media(control),
            );
        } else {
            ui.p.icon(
                glyph,
                cx + dx,
                cy,
                small * 0.75,
                1.0,
                side_ink.with_alpha(0.35),
            );
        }
    }
}

/// The song as a row of bars of a fixed shape (each song its own), lit up
/// to where it has played and breathing while it plays.
fn spectrum_bars(
    ui: &mut Ui,
    track: Option<&crate::media::Track>,
    r: Rect,
    main: Color,
    playing: bool,
) {
    let p = *ui.pal;
    let (position, duration) = position_of(track);
    let done = if duration > 0.0 {
        (position / duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let seed = track.map_or(7_u32, |t| {
        t.title.bytes().fold(2_166_136_261_u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(16_777_619)
        })
    });
    let (bar, gap) = (3.0_f32, 3.5_f32);
    let count = ((r.w + gap) / (bar + gap)).floor().max(1.0) as usize;
    let cy = r.y + r.h / 2.0;
    let time = anim_time(Instant::now());
    for i in 0..count {
        let mut h = seed.wrapping_add((i as u32).wrapping_mul(2_654_435_761));
        h ^= h >> 15;
        h = h.wrapping_mul(2_246_822_519);
        h ^= h >> 13;
        let rnd = (h & 0xffff) as f32 / 65535.0;
        let shape = 0.55 + 0.45 * (i as f32 * 0.35).sin().abs();
        let mut amp = (0.22 + 0.78 * rnd) * shape;
        if playing {
            amp *= 0.82 + 0.18 * (time * 6.0 + i as f32 * 0.7).sin();
        }
        let bh = (r.h * amp).max(bar);
        let x = r.x + i as f32 * (bar + gap);
        let lit = (i as f32 + 0.5) / count as f32 <= done;
        let c = if lit {
            main
        } else {
            p.on_surface.with_alpha(0.28)
        };
        ui.p.rect(Rect::new(x, cy - bh / 2.0, bar, bh), bar / 2.0, c);
    }
}

/// Spectrum: the cover beside the names, the song as a row of bars and
/// the controls under them.
fn music_spectrum(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, on_main, _) = accent(ui, widget);
    let track = ui.state.media.clone();
    let track = track.as_ref();
    ambient_wash(ui, widget, card, 0.6);
    let (title, artist) = title_and_artist(track);
    let playing = track.is_some_and(|t| t.playing);
    let side = if widget.shows("cover") {
        r.h.min(r.w * 0.38)
    } else {
        0.0
    };
    if side > 0.0 {
        let cover = Rect::new(r.x, r.y + (r.h - side) / 2.0, side, side);
        ui.p.glow(
            cover,
            t.rounding.large,
            Color::rgba(0.0, 0.0, 0.0, 0.35),
            8.0,
        );
        cover_art(ui, track, cover, t.rounding.large, main);
    }
    let x = r.x + side + if side > 0.0 { t.spacing.large } else { 0.0 };
    let w = r.right() - x;
    let mut y = r.y;
    let line = t.font.large * 1.45;
    if widget.shows("title") {
        ui.p.text(
            &title,
            Rect::new(x, y, w, line),
            TextStyle::new(t.font.large * 1.15)
                .weight(750.0)
                .face(&widget.font),
            p.on_surface,
        );
        y += line;
    }
    if widget.shows("artist") {
        ui.p.text(
            &artist,
            Rect::new(x, y, w, line * 0.75),
            TextStyle::new(t.font.normal).weight(500.0),
            p.on_surface_variant,
        );
        y += line * 0.75;
    }
    let controls_h = if widget.shows("controls") {
        (r.h * 0.24).clamp(26.0, 38.0)
    } else {
        0.0
    };
    let top = y + t.spacing.small;
    let bars = Rect::new(
        x,
        top,
        w,
        (r.bottom() - controls_h - t.spacing.small - top).max(0.0),
    );
    if widget.shows("progress") && bars.h > 8.0 {
        spectrum_bars(ui, track, bars, main, playing);
    }
    if controls_h > 0.0 {
        let row = Rect::new(x, r.bottom() - controls_h, w, controls_h);
        trio(ui, track, row, main, on_main, p.on_surface);
    }
}

/// Record: the whole disc, its grooves catching the light and the cover as
/// its label, turning while the song plays; the names, the bar with its
/// times and the controls beside it.
fn music_record(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, on_main, _) = accent(ui, widget);
    let track = ui.state.media.clone();
    let track = track.as_ref();
    ambient_wash(ui, widget, card, 0.5);
    let d = r.h.min(r.w * 0.42);
    let radius = d / 2.0;
    let (dcx, dcy) = (r.x + radius, r.y + r.h / 2.0);
    let (position, _) = position_of(track);
    let turn = position * 40.0;
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    ui.p.glow(
        Rect::new(dcx - radius, dcy - radius, d, d),
        radius,
        Color::rgba(0.0, 0.0, 0.0, 0.5),
        10.0,
    );
    if track.is_some() {
        ui.click(
            Rect::new(dcx - radius, dcy - radius, d, d),
            Action::OpenPlayer,
        );
    }
    ui.p.circle(dcx, dcy, radius, Color::rgba(0.05, 0.05, 0.06, 1.0));
    for k in 0..14 {
        let g = radius * (0.5 + k as f32 * 0.034);
        let a = if k % 3 == 0 { 0.08 } else { 0.045 };
        ui.p.arc(dcx, dcy, g, 0.0, TAU, 0.7, white(a));
    }
    ui.p.arc(dcx, dcy, radius - 0.5, 0.0, TAU, 1.0, white(0.1));
    // Light caught on the grooves, turning with the disc.
    ui.p.rotated(turn, dcx, dcy, |painter| {
        for start in [-0.5, PI - 0.5] {
            painter.arc(
                dcx,
                dcy,
                radius * 0.75,
                start,
                0.8,
                radius * 0.4,
                white(0.05),
            );
        }
    });
    let label_r = radius * 0.46;
    let label = Rect::new(dcx - label_r, dcy - label_r, label_r * 2.0, label_r * 2.0);
    ui.p.rotated(turn, dcx, dcy, |painter| {
        if let Some(art) = track.and_then(|t| t.artwork.clone()) {
            painter.image(art_key(track), &art, label, label_r);
        } else {
            painter.circle(dcx, dcy, label_r, main);
        }
    });
    ui.p.circle(dcx, dcy, radius * 0.04, Color::rgba(0.05, 0.05, 0.06, 1.0));
    // Names, bar and controls.
    let x = dcx + radius + t.spacing.large * 1.3;
    let w = r.right() - x;
    let (title, artist) = title_and_artist(track);
    let controls_h = if widget.shows("controls") {
        (r.h * 0.24).clamp(26.0, 38.0)
    } else {
        0.0
    };
    let line = t.font.large * 1.45;
    let mut y = r.y + (r.h * 0.06).min(8.0);
    if widget.shows("title") {
        ui.p.text(
            &title,
            Rect::new(x, y, w, line),
            TextStyle::new(t.font.large * 1.15)
                .weight(750.0)
                .face(&widget.font),
            p.on_surface,
        );
        y += line;
    }
    if widget.shows("artist") {
        ui.p.text(
            &artist,
            Rect::new(x, y, w, line * 0.75),
            TextStyle::new(t.font.normal).weight(500.0),
            p.on_surface_variant,
        );
        y += line * 0.75;
    }
    y += t.spacing.medium;
    let room = r.bottom() - controls_h - y;
    if room > 4.0 {
        progress_line(ui, widget, track, Rect::new(x, y, w, room), main);
    }
    if controls_h > 0.0 {
        let row = Rect::new(x, r.bottom() - controls_h, w, controls_h);
        trio(ui, track, row, main, on_main, p.on_surface);
    }
}

/// Front: the cover fills the whole card, a shade rises from its foot, and
/// the title in large capitals, the artist and the controls sit on it.
fn music_front(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect) {
    let radius = ui.t.rounding.extra_large;
    music_front_at(ui, widget, card, r, radius);
}

/// The front style at a card of corner `radius` (the dashboard's are
/// rounder than widgets').
pub(crate) fn music_front_at(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect, radius: f32) {
    let t = *ui.t;
    let (main, on_main, _) = accent(ui, widget);
    let track = ui.state.media.clone();
    let track = track.as_ref();
    let (title, artist) = title_and_artist(track);
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    let black = |a: f32| Color::rgba(0.0, 0.0, 0.0, a);
    cover_art(ui, track, card, radius, main);
    ui.p.rect_vgradient(
        Rect::new(card.x, card.y + card.h * 0.3, card.w, card.h * 0.7),
        radius,
        black(0.0),
        black(0.66),
    );
    let controls_h = if widget.shows("controls") {
        (r.w * 0.14).clamp(30.0, 42.0)
    } else {
        0.0
    };
    let mut bottom = r.bottom()
        - controls_h
        - if controls_h > 0.0 {
            t.spacing.large
        } else {
            0.0
        };
    // A thin line of the song's progress over the controls.
    let (position, duration) = position_of(track);
    if widget.shows("progress") && duration > 0.0 {
        let done = (position / duration).clamp(0.0, 1.0);
        let bar = Rect::new(r.x, bottom - 3.0, r.w, 3.0);
        ui.p.rect(bar, 1.5, white(0.25));
        ui.p.rect(
            Rect::new(bar.x, bar.y, (bar.w * done).max(3.0), 3.0),
            1.5,
            white(0.95),
        );
        bottom -= 3.0 + t.spacing.medium;
    }
    if widget.shows("artist") {
        let h = t.font.normal * 1.5;
        let at = Rect::new(r.x, bottom - h, r.w, h);
        ui.p.text(
            &artist,
            at,
            TextStyle::new(t.font.normal * 1.05).weight(500.0),
            white(0.86),
        );
        bottom -= h + t.spacing.small;
    }
    if widget.shows("title") {
        let size = (r.w * 0.13).clamp(t.font.large * 1.2, t.font.large * 2.0);
        let style = TextStyle::new(size).weight(800.0).face(&widget.font).wrap();
        let upper = title.to_uppercase();
        let (tw, _) = ui.p.measure(&upper, style);
        let lines = (tw / r.w).ceil().clamp(1.0, 2.0);
        let h = lines * size * 1.4;
        let at = Rect::new(r.x, bottom - h, r.w, h);
        let shade = Rect::new(at.x + 1.0, at.y + 2.0, at.w, at.h);
        ui.p.text(&upper, shade, style, black(0.35));
        ui.p.text(&upper, at, style, white(1.0));
    }
    if controls_h > 0.0 {
        let row = Rect::new(r.x, r.bottom() - controls_h, r.w, controls_h);
        trio(ui, track, row, main, on_main, white(0.95));
    }
}

/// Drip: a card of dark liquid glass with the cover inside it, the names,
/// the progress and the controls at its foot; its drips hang
/// under it (see `drip`).
fn music_drip(ui: &mut Ui, widget: &Widget, card: Rect) {
    let t = *ui.t;
    let (main, _, _) = accent(ui, widget);
    let main = if widget.color == "primary" {
        ui.state.cover_color.unwrap_or(main)
    } else {
        main
    };
    let track = ui.state.media.clone();
    let track = track.as_ref();
    let cover = widget.shows("cover").then(|| art_key(track));
    let body = crate::modules::drip::body(ui, widget, card, main, cover);
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    // Light of the glass' colour, for what is lit on it.
    let glow = Color::rgba(
        0.35 + main.r * 0.65,
        0.35 + main.g * 0.65,
        0.35 + main.b * 0.65,
        1.0,
    );
    let (title, artist) = title_and_artist(track);
    let pad = body.w * 0.085;
    let r = Rect::new(body.x + pad, body.y, body.w - pad * 2.0, body.h - pad);
    // From the foot up, each part as big as the card is wide.
    let mut bottom = r.bottom();
    if widget.shows("controls") {
        let h = (r.w * 0.2).clamp(34.0, 76.0);
        drip_controls(ui, track, Rect::new(r.x, bottom - h, r.w, h), glow);
        bottom -= h + r.w * 0.05;
    }
    let (position, duration) = position_of(track);
    if widget.shows("time") && duration > 0.0 {
        let size = time_size(ui, r.w);
        let style = TextStyle::new(size).weight(500.0);
        let h = size * 1.4;
        let at = Rect::new(r.x, bottom - h, r.w, h);
        ui.p.text(&format_time(position), at, style, white(0.82));
        let total = format_time(duration);
        let (tw, _) = ui.p.measure(&total, style);
        ui.p.text(
            &total,
            Rect::new(r.right() - tw - 1.0, at.y, tw + 2.0, h),
            style,
            white(0.82),
        );
        bottom -= h + t.spacing.small;
    }
    if widget.shows("progress") && duration > 0.0 {
        let thick = (r.w * 0.016).clamp(3.0, 7.0);
        let done = (position / duration).clamp(0.0, 1.0);
        let knob = thick * 1.25;
        let bar = Rect::new(r.x, bottom - knob - thick / 2.0, r.w, thick);
        ui.p.rect(bar, thick / 2.0, white(0.18));
        let lit = Rect::new(bar.x, bar.y, (bar.w * done).max(thick), thick);
        ui.p.glow(lit, thick / 2.0, glow.with_alpha(0.55), thick * 1.6);
        ui.p.rect(lit, thick / 2.0, white(0.97));
        let (kx, ky) = (
            (bar.x + bar.w * done).clamp(bar.x + knob, bar.right() - knob),
            bar.y + thick / 2.0,
        );
        let dot = Rect::new(kx - knob, ky - knob, knob * 2.0, knob * 2.0);
        ui.p.glow(dot, knob, glow.with_alpha(0.95), knob * 2.4);
        ui.p.circle(kx, ky, knob, white(1.0));
        bottom -= knob * 2.0 + r.w * 0.04;
    }
    if widget.shows("artist") {
        let size = (r.w * 0.066).clamp(t.font.smaller, t.font.large * 1.4);
        let h = size * 1.4;
        ui.p.text(
            &artist,
            Rect::new(r.x, bottom - h, r.w, h),
            TextStyle::new(size).weight(450.0),
            white(0.76),
        );
        bottom -= h;
    }
    if widget.shows("title") {
        // Large, and smaller for a long name before it is cut.
        let most = (r.w * 0.105).clamp(t.font.normal, t.font.large * 2.4);
        let style = |size: f32| TextStyle::new(size).weight(800.0).face(&widget.font);
        let (tw, _) = ui.p.measure(&title, style(most));
        let size = (most * (r.w / tw.max(1.0)).min(1.0)).max(most * 0.68);
        let h = most * 1.35;
        let at = Rect::new(r.x, bottom - h, r.w, h);
        let shade = Rect::new(at.x, at.y + 1.5, at.w, at.h);
        ui.p.text(&title, shade, style(size), Color::rgba(0.0, 0.0, 0.0, 0.5));
        ui.p.text(&title, at, style(size), white(1.0));
    }
}

/// The drip card's controls: shuffle and repeat at the ends, as the song's
/// player has them, and a ring of light around play.
fn drip_controls(ui: &mut Ui, track: Option<&crate::media::Track>, row: Rect, glow: Color) {
    let (cx, cy) = row.center();
    let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
    let half = row.h / 2.0;
    let ring = Rect::new(cx - half, cy - half, row.h, row.h);
    let can = track.is_some_and(|t| t.toggle);
    ui.p.glow(
        ring,
        half,
        glow.with_alpha(if can { 0.6 } else { 0.2 }),
        row.h * 0.28,
    );
    ui.p.rect_vgradient(
        ring,
        half,
        Color::rgba(glow.r * 0.06, glow.g * 0.06, glow.b * 0.06, 0.95),
        Color::rgba(glow.r * 0.28, glow.g * 0.28, glow.b * 0.28, 0.95),
    );
    ui.p.outline(
        ring,
        half,
        (row.h * 0.028).max(1.2),
        glow.with_alpha(if can { 0.95 } else { 0.4 }),
    );
    let glyph = if track.is_some_and(|t| t.playing) {
        icons::PAUSE
    } else {
        icons::PLAY_ARROW
    };
    if can {
        ui.icon_button(
            ring,
            glyph,
            row.h * 0.56,
            1.0,
            None,
            white(1.0),
            Action::Media(Control::PlayPause),
        );
    } else {
        ui.p.icon(glyph, cx, cy, row.h * 0.56, 1.0, white(0.4));
    }
    let shuffle = track.and_then(|t| t.shuffle);
    let repeat = track.and_then(|t| t.repeat);
    let side = row.h * 0.62;
    let end = row.w / 2.0 - side * 0.32;
    let near = (row.w * 0.262).max(half + side * 0.45);
    let lit = |on: bool| if on { glow } else { glow.with_alpha(0.55) };
    for (dx, glyph, size, control, ink) in [
        (
            -near,
            icons::SKIP_PREVIOUS,
            0.95,
            track
                .is_some_and(|t| t.previous)
                .then_some(Control::Previous),
            white(0.95),
        ),
        (
            near,
            icons::SKIP_NEXT,
            0.95,
            track.is_some_and(|t| t.next).then_some(Control::Next),
            white(0.95),
        ),
        (
            -end,
            icons::SHUFFLE,
            0.62,
            shuffle.map(|_| Control::Shuffle),
            lit(shuffle == Some(true)),
        ),
        (
            end,
            if repeat == Some(crate::media::Repeat::One) {
                icons::REPEAT_ONE
            } else {
                icons::REPEAT
            },
            0.62,
            repeat.map(|_| Control::Repeat),
            lit(repeat.is_some_and(|r| r != crate::media::Repeat::Off)),
        ),
    ] {
        let at = Rect::new(cx + dx - side / 2.0, cy - side / 2.0, side, side);
        match control {
            Some(control) => {
                ui.icon_button(
                    at,
                    glyph,
                    side * size,
                    1.0,
                    None,
                    ink,
                    Action::Media(control),
                );
            }
            None => {
                ui.p.icon(glyph, cx + dx, cy, side * size, 1.0, white(0.25));
            }
        }
    }
}

// ---- lyrics --------------------------------------------------------------

/// A word of the line being sung, where it is and how far it is sung.
struct SungWord {
    text: String,
    rect: Rect,
    /// 0 before it starts, 1 once it is over, between while it is sung.
    progress: f32,
    /// Seconds since it started (negative before).
    since: f32,
}

/// The line being sung at the song's position: its index and the position
/// (lyrics offset included).
fn lyric_now(ui: &Ui) -> Option<(usize, std::time::Duration)> {
    let view = ui.state.lyrics.as_ref()?;
    let timeline = ui.state.media.as_ref()?.timeline?;
    let mut position = timeline.position_at(Instant::now());
    let offset = std::time::Duration::from_millis(u64::from(view.offset_ms.unsigned_abs()));
    position = if view.offset_ms >= 0 {
        position + offset
    } else {
        position.saturating_sub(offset)
    };
    let index = norbanner_core::lyrics::index_at(&view.lines, position).or(view.current)?;
    Some((index, position))
}

/// Lays a line's words out in rows inside `area`, at the largest size that
/// fits (down to a small one), the block resting on the area's bottom.
/// Returns the words and the size used.
fn lay_words(
    ui: &mut Ui,
    line: &norbanner_core::lyrics::Line,
    position: std::time::Duration,
    next_at: Option<std::time::Duration>,
    area: Rect,
    style: TextStyle,
    max_size: f32,
) -> (Vec<SungWord>, f32) {
    // The words and when each is sung (from the lyrics' timing).
    let mut words: Vec<(String, f32, f32)> = Vec::new();
    let mut start = 0;
    for (k, word) in line.words.iter().enumerate() {
        let text = line
            .text
            .get(start..word.end)
            .unwrap_or_default()
            .trim()
            .to_string();
        start = word.end;
        let begin = word.at.as_secs_f32();
        let end = line
            .words
            .get(k + 1)
            .map(|w| w.at.as_secs_f32())
            .or_else(|| next_at.map(|n| n.as_secs_f32()))
            .unwrap_or(begin + 0.8)
            .min(begin + 2.5)
            .max(begin + 0.05);
        if !text.is_empty() {
            words.push((text, begin, end));
        }
    }
    if words.is_empty() {
        words = line
            .text
            .split_whitespace()
            .map(|w| {
                (
                    w.to_string(),
                    line.at.as_secs_f32(),
                    line.at.as_secs_f32() + 0.3,
                )
            })
            .collect();
    }
    let now = position.as_secs_f32();
    // Largest size whose rows fit the height.
    let mut size = max_size;
    let rows = loop {
        let s = style_sized(style, size);
        let space = size * 0.3;
        let mut rows: Vec<Vec<(usize, f32)>> = vec![Vec::new()];
        let mut width = 0.0;
        for (i, (text, _, _)) in words.iter().enumerate() {
            let (w, _) = ui.p.measure(text, s);
            let extra = if rows.last().is_some_and(|r| !r.is_empty()) {
                space
            } else {
                0.0
            };
            if width + extra + w > area.w && rows.last().is_some_and(|r| !r.is_empty()) {
                rows.push(Vec::new());
                width = 0.0;
            } else {
                width += extra;
            }
            width += w;
            if let Some(row) = rows.last_mut() {
                row.push((i, w));
            }
        }
        let height = rows.len() as f32 * size * 1.28;
        if height <= area.h || size <= 11.0 {
            break rows;
        }
        size = (size * 0.9).max(11.0);
    };
    let line_h = size * 1.28;
    let space = size * 0.3;
    // Rows that do not fit even so: the latest ones stay (they are sung).
    let shown = ((area.h / line_h).floor() as usize).max(1);
    let skip = rows.len().saturating_sub(shown);
    let rows = &rows[skip..];
    let top = area.bottom() - rows.len() as f32 * line_h;
    let mut out = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let total: f32 =
            row.iter().map(|(_, w)| w).sum::<f32>() + space * row.len().saturating_sub(1) as f32;
        let mut x = area.x + (area.w - total) / 2.0;
        let y = top + r as f32 * line_h;
        for &(i, w) in row {
            let (text, begin, end) = &words[i];
            out.push(SungWord {
                text: text.clone(),
                rect: Rect::new(x, y, w, line_h),
                progress: ((now - begin) / (end - begin)).clamp(0.0, 1.0),
                since: now - begin,
            });
            x += w + space;
        }
    }
    (out, size)
}

fn style_sized(style: TextStyle, size: f32) -> TextStyle {
    TextStyle { size, ..style }
}

/// The lyrics, alive: words fill, pop, bob or glow as they are sung,
/// following the song; each new line slides in. Long lines wrap and shrink
/// to fit, resting at the bottom.
fn lyrics(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, _, _) = accent(ui, widget);
    if widget.style == "beautiful"
        && super::lyric_fx::widget(
            ui,
            card,
            r,
            t.rounding.extra_large,
            &widget.font,
            &widget.background,
            norbanner_config::parse_hex(&widget.color).map(Color::from_u32),
        )
    {
        return;
    }
    ambient_wash(ui, widget, card, 0.5);
    let track = ui.state.media.clone();
    let mut area = r;
    if widget.shows("title")
        && let Some(track) = &track
    {
        let head = t.font.smaller * 1.6;
        let label = if track.artist.is_empty() {
            track.title.clone()
        } else {
            format!("{} · {}", track.title, track.artist)
        };
        ui.p.text(
            &label,
            Rect::new(r.x, r.y, r.w, head),
            TextStyle::new(t.font.smaller).weight(500.0).center(),
            p.on_surface_variant,
        );
        area = Rect::new(r.x, r.y + head, r.w, r.h - head);
    }
    let Some((index, position)) = lyric_now(ui) else {
        let note = if track.is_none() {
            text().nothing_playing
        } else {
            crate::strings::word("nothing_lyrics")
        };
        ui.p.text(
            note,
            area,
            TextStyle::new(t.font.normal).center(),
            p.on_surface_variant,
        );
        return;
    };
    let Some(view) = ui.state.lyrics.clone() else {
        return;
    };
    let line = &view.lines[index];
    let next = view.lines.get(index + 1);
    let effect = widget.style.as_str();
    let time = anim_time(ui.now);
    // The next line, small and faint, when there is room for it.
    let mut words_area = area;
    if effect == "lines"
        && area.h > 90.0
        && let Some(next) = next.filter(|n| !n.text.is_empty())
    {
        let h = (area.h * 0.28).min(t.font.normal * 2.6);
        words_area = Rect::new(area.x, area.y, area.w, area.h - h);
        ui.p.text(
            &next.text,
            Rect::new(area.x, area.bottom() - h, area.w, h),
            TextStyle::new(t.font.normal)
                .center()
                .wrap()
                .face(&widget.font),
            p.on_surface_variant.with_alpha(0.6),
        );
    }
    let weight = if effect == "neon" { 800.0 } else { 700.0 };
    let style = TextStyle::new(20.0).weight(weight).face(&widget.font);
    let max_size = (words_area.h * 0.42).clamp(14.0, 46.0);
    let (words, size) = lay_words(
        ui,
        line,
        position,
        next.map(|n| n.at),
        words_area,
        style,
        max_size,
    );
    let style = style_sized(style, size);
    // Each new line slides up and fades in.
    let entered = (position.saturating_sub(line.at).as_secs_f32() / 0.32).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - entered).powi(3);
    let lift = (1.0 - ease) * size * 0.8;
    let typed_chars = if effect == "typewriter" {
        // Characters typed so far: every sung word, and part of the one
        // being sung.
        words
            .iter()
            .map(|w| (w.text.chars().count() as f32 * w.progress).round() as usize)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    ui.p.faded(ease, |painter| {
        for (i, word) in words.iter().enumerate() {
            let rect = Rect::new(word.rect.x, word.rect.y + lift, word.rect.w, word.rect.h);
            let (cx, cy) = rect.center();
            let active = word.progress > 0.0 && word.progress < 1.0;
            let sung = word.progress >= 1.0;
            match effect {
                "pop" => {
                    if word.since < 0.0 {
                        painter.text(&word.text, rect, style, p.on_surface.with_alpha(0.12));
                        continue;
                    }
                    // A springy pop as the word arrives.
                    let s = word.since;
                    let scale = 1.0 + 0.45 * (-7.0 * s).exp() * (16.0 * s).cos();
                    let colour = if active { main } else { p.on_surface };
                    painter.scaled(scale.max(0.3), cx, cy, |painter| {
                        if active {
                            painter.glow(rect.inset(4.0), 8.0, main.with_alpha(0.35), 10.0);
                        }
                        painter.text(&word.text, rect, style, colour);
                    });
                }
                "wave" => {
                    let bob = (time * 3.2 + i as f32 * 0.7).sin() * size * 0.07;
                    let jump = if active {
                        -(word.progress * PI).sin() * size * 0.28
                    } else {
                        0.0
                    };
                    let moved = Rect::new(rect.x, rect.y + bob + jump, rect.w, rect.h);
                    let colour = if active {
                        main
                    } else if sung {
                        p.on_surface
                    } else {
                        p.on_surface.with_alpha(0.45)
                    };
                    painter.text(&word.text, moved, style, colour);
                }
                "neon" => {
                    let flicker = 0.86 + 0.14 * (time * 23.0 + i as f32 * 1.7).sin().abs();
                    let strength = if active {
                        1.0
                    } else if sung {
                        0.7
                    } else {
                        0.25
                    };
                    painter.glow(
                        rect.inset(6.0),
                        10.0,
                        main.with_alpha(0.5 * strength * flicker),
                        14.0,
                    );
                    let colour = if active {
                        Color::rgba(1.0, 1.0, 1.0, flicker)
                    } else {
                        main.with_alpha((0.35 + 0.65 * strength) * flicker)
                    };
                    painter.text(&word.text, rect, style, colour);
                }
                "typewriter" => {
                    let shown = typed_chars.get(i).copied().unwrap_or(0);
                    if shown == 0 {
                        continue;
                    }
                    let partial: String = word.text.chars().take(shown).collect();
                    painter.text(
                        &partial,
                        rect,
                        style,
                        if active { main } else { p.on_surface },
                    );
                    if active && (time * 2.0).fract() < 0.6 {
                        let (w, _) = painter.measure(&partial, style);
                        let x = rect.x + w + 2.0;
                        painter.rect(Rect::new(x, cy - size * 0.45, 2.0, size * 0.9), 1.0, main);
                    }
                }
                // Karaoke (and the classic two lines): colour fills each
                // word as it is sung; the word being sung grows and glows.
                _ => {
                    let bump = if active {
                        (word.progress * PI).sin() * 0.08
                    } else {
                        0.0
                    };
                    painter.scaled(1.0 + bump, cx, cy, |painter| {
                        if active {
                            painter.glow(rect.inset(5.0), 8.0, main.with_alpha(0.3), 10.0);
                        }
                        let base = if sung {
                            main
                        } else {
                            p.on_surface.with_alpha(0.5)
                        };
                        painter.text(&word.text, rect, style, base);
                        if active {
                            painter.clip(Rect::new(rect.x, rect.y, rect.w * word.progress, rect.h));
                            painter.text(&word.text, rect, style, main);
                            painter.unclip();
                        }
                    });
                }
            }
        }
    });
}

// ---- music: glass and wave -------------------------------------------------

/// Shuffle: two crossing paths with arrowheads, drawn (the icon font has no
/// such glyph).
fn draw_shuffle(ui: &mut Ui, cx: f32, cy: f32, size: f32, c: Color) {
    let h = size * 0.36;
    let w = 1.8;
    ui.p.line((cx - h, cy - h * 0.7), (cx + h, cy + h * 0.7), w, c);
    ui.p.line((cx - h, cy + h * 0.7), (cx + h, cy - h * 0.7), w, c);
    let a = h * 0.45;
    for (tip, dir) in [
        ((cx + h, cy - h * 0.7), -1.0),
        ((cx + h, cy + h * 0.7), 1.0),
    ] {
        ui.p.line(tip, (tip.0 - a, tip.1), w, c);
        ui.p.line(tip, (tip.0, tip.1 - dir * a), w, c);
    }
}

/// Repeat: a loop with an arrow; `one` adds a dot for "this song".
fn draw_repeat(ui: &mut Ui, cx: f32, cy: f32, size: f32, c: Color, one: bool) {
    let (hw, hh) = (size * 0.36, size * 0.24);
    let w = 1.8;
    ui.p.line((cx - hw, cy - hh), (cx + hw, cy - hh), w, c);
    ui.p.line((cx + hw, cy - hh), (cx + hw, cy + hh * 0.3), w, c);
    ui.p.line((cx + hw, cy + hh), (cx - hw, cy + hh), w, c);
    ui.p.line((cx - hw, cy + hh), (cx - hw, cy - hh * 0.3), w, c);
    let a = hh * 0.8;
    ui.p.line((cx + hw, cy - hh), (cx + hw - a, cy - hh - a), w, c);
    ui.p.line((cx - hw, cy + hh), (cx - hw + a, cy + hh + a), w, c);
    if one {
        ui.p.circle(cx, cy, size * 0.09, c);
    }
}

/// A toggle drawn by hand (shuffle or repeat): accent when on.
fn toggle_button(
    ui: &mut Ui,
    b: Rect,
    on: bool,
    main: Color,
    action: Action,
    kind: Control,
    repeat: Repeat,
) {
    let p = *ui.pal;
    let colour = if on { main } else { p.on_surface_variant };
    ui.button(b, b.w / 2.0, p.on_surface, action);
    let (cx, cy) = b.center();
    match kind {
        Control::Shuffle => draw_shuffle(ui, cx, cy, b.w * 0.8, colour),
        _ => draw_repeat(ui, cx, cy, b.w * 0.8, colour, repeat == Repeat::One),
    }
    if on {
        ui.p.circle(cx, b.bottom() - 2.0, 1.6, main);
    }
}

/// Little bars that dance with the music (smoothly, from the song's
/// position, while it plays).
fn equalizer(ui: &mut Ui, right: f32, top: f32, h: f32, playing: bool, c: Color) {
    let (position, _) = position_of(ui.state.media.as_ref());
    let second = position * 2.2;
    let (bar, gap) = (3.0, 3.0);
    for i in 0..4 {
        let level = if playing {
            0.35 + 0.65 * (((second * 1.7 + i as f32 * 2.3).sin() + 1.0) / 2.0)
        } else {
            0.25
        };
        let bh = (h * level).max(3.0);
        let x = right - (4 - i) as f32 * (bar + gap) + gap;
        ui.p.rect(Rect::new(x, top + h - bh, bar, bh), bar / 2.0, c);
    }
}

/// Previous, play/pause, next, with shuffle and repeat on the sides when
/// the player offers them, across `row`.
#[allow(clippy::too_many_arguments)]
fn transport(
    ui: &mut Ui,
    track: Option<&crate::media::Track>,
    row: Rect,
    main: Color,
    play_fill: Color,
    play_ink: Color,
) {
    let p = *ui.pal;
    let size = row.h;
    let small = size * 0.62;
    let playing = track.is_some_and(|t| t.playing);
    let (cx, cy) = row.center();
    let step = (row.w / 4.6).min(size * 1.5);
    // Play in the middle.
    let play = Rect::new(cx - size / 2.0, cy - size / 2.0, size, size);
    if track.is_some_and(|t| t.toggle) {
        ui.p.glow(play, size / 2.0, main.with_alpha(0.45), 10.0);
        ui.icon_button(
            play,
            if playing {
                icons::PAUSE
            } else {
                icons::PLAY_ARROW
            },
            size * 0.52,
            1.0,
            Some(play_fill),
            play_ink,
            Action::Media(Control::PlayPause),
        );
    } else {
        ui.p.icon(icons::PLAY_ARROW, cx, cy, size * 0.52, 1.0, p.outline);
    }
    let side = |ui: &mut Ui, dx: f32, glyph: char, control: Control, enabled: bool| {
        let b = Rect::new(cx + dx - small / 2.0, cy - small / 2.0, small, small);
        if enabled {
            ui.icon_button(
                b,
                glyph,
                small * 0.7,
                1.0,
                None,
                p.on_surface,
                Action::Media(control),
            );
        } else {
            ui.p.icon(glyph, cx + dx, cy, small * 0.7, 1.0, p.outline);
        }
    };
    side(
        ui,
        -step,
        icons::SKIP_PREVIOUS,
        Control::Previous,
        track.is_some_and(|t| t.previous),
    );
    side(
        ui,
        step,
        icons::SKIP_NEXT,
        Control::Next,
        track.is_some_and(|t| t.next),
    );
    if let Some(on) = track.and_then(|t| t.shuffle) {
        let b = Rect::new(
            cx - step * 2.0 - small / 2.0,
            cy - small / 2.0,
            small,
            small,
        );
        toggle_button(
            ui,
            b,
            on,
            main,
            Action::Media(Control::Shuffle),
            Control::Shuffle,
            Repeat::Off,
        );
    }
    if let Some(mode) = track.and_then(|t| t.repeat) {
        let b = Rect::new(
            cx + step * 2.0 - small / 2.0,
            cy - small / 2.0,
            small,
            small,
        );
        toggle_button(
            ui,
            b,
            mode != Repeat::Off,
            main,
            Action::Media(Control::Repeat),
            Control::Repeat,
            mode,
        );
    }
}

/// The song's cover as a soft wash of colour over the card (never its
/// shapes or letters), then the theme's surface over it so text reads.
fn ambient_wash(ui: &mut Ui, widget: &Widget, card: Rect, amount: f32) {
    if widget.background == "none" {
        return;
    }
    let Some((id, wash)) = ui.state.ambient.clone() else {
        return;
    };
    let radius = ui.t.rounding.extra_large;
    let key = state::image_key(&format!("ambient:{id}"));
    ui.p.faded(amount, |painter| painter.image(key, &wash, card, radius));
    ui.p.rect(card, radius, ui.pal.surface.with_alpha(0.28));
}

fn position_of(track: Option<&crate::media::Track>) -> (f32, f32) {
    track
        .and_then(|t| t.timeline)
        .map_or((0.0, 0.0), |timeline| {
            (
                timeline.position_at(Instant::now()).as_secs_f32(),
                timeline.duration.as_secs_f32(),
            )
        })
}

fn art_key(track: Option<&crate::media::Track>) -> u64 {
    state::image_key(&format!(
        "cover:{}:{}",
        track.map_or("", |t| &t.title),
        track
            .and_then(|t| t.artwork.as_ref())
            .map_or(0, |a| a.width)
    ))
}

fn title_and_artist(track: Option<&crate::media::Track>) -> (String, String) {
    let s = text();
    match track {
        Some(track) => (
            track.title.clone(),
            if track.artist.is_empty() {
                s.unknown_artist.to_string()
            } else {
                track.artist.clone()
            },
        ),
        None => (s.nothing_playing.to_string(), String::new()),
    }
}

/// Glass: the cover beside the title, a dancing equalizer, the times
/// around the progress bar, and the controls in a row below.
fn music_glass(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, _, _) = accent(ui, widget);
    let track = ui.state.media.clone();
    let track = track.as_ref();
    let radius = t.rounding.extra_large;
    let _ = radius;
    ambient_wash(ui, widget, card, 0.6);
    let (title, artist) = title_and_artist(track);
    let playing = track.is_some_and(|t| t.playing);
    // Rows: header (cover + names), times and bar, controls.
    let controls_h = (r.h * 0.3).clamp(30.0, 46.0);
    let time_h = 16.0;
    let cover = (r.h - controls_h - time_h - t.spacing.medium * 2.0).clamp(36.0, 72.0);
    let head = Rect::new(r.x, r.y, r.w, cover);
    let cover_rect = Rect::new(head.x, head.y, cover, cover);
    match track.and_then(|t| t.artwork.clone()) {
        Some(art) => {
            ui.click(cover_rect, Action::OpenPlayer);
            ui.p.image(art_key(track), &art, cover_rect, t.rounding.medium)
        }
        None => {
            ui.p.rect(cover_rect, t.rounding.medium, main.with_alpha(0.85));
            let (cx, cy) = cover_rect.center();
            ui.p.icon(icons::MUSIC_NOTE, cx, cy, cover * 0.45, 1.0, p.on_primary);
        }
    }
    let eq_w = 4.0 * 6.0;
    let text_x = cover_rect.right() + t.spacing.large;
    let text_w = head.right() - text_x - eq_w - t.spacing.medium;
    let (cy, line) = (head.y + head.h / 2.0, t.font.large * 1.35);
    ui.p.text(
        &title,
        Rect::new(text_x, cy - line, text_w, line),
        TextStyle::new(t.font.large).weight(650.0),
        p.on_surface,
    );
    ui.p.text(
        &artist,
        Rect::new(text_x, cy, text_w, line * 0.85),
        TextStyle::new(t.font.normal),
        p.on_surface_variant,
    );
    equalizer(ui, head.right(), cy - 10.0, 20.0, playing, main);
    // Times and bar.
    let y = head.bottom() + t.spacing.medium;
    let (position, duration) = position_of(track);
    let style = TextStyle::new(time_size(ui, r.w));
    let left = format_time(position);
    let right = if duration > 0.0 {
        format!("-{}", format_time(duration - position))
    } else {
        String::new()
    };
    let (lw, _) = ui.p.measure(&left, style);
    let (rw, _) = ui.p.measure("-00:00", style);
    ui.p.text(
        &left,
        Rect::new(r.x, y, lw, time_h),
        style,
        p.on_surface_variant,
    );
    ui.p.text(
        &right,
        Rect::new(r.right() - rw, y, rw, time_h),
        style,
        p.on_surface_variant,
    );
    let bar = Rect::new(
        r.x + lw + 10.0,
        y + time_h / 2.0 - 2.0,
        r.w - lw - rw - 20.0,
        4.0,
    );
    ui.p.rect(bar, 2.0, p.on_surface.with_alpha(0.16));
    let done = if duration > 0.0 {
        (position / duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if done > 0.0 {
        ui.p.rect(
            Rect::new(bar.x, bar.y, (bar.w * done).max(4.0), 4.0),
            2.0,
            p.on_surface.with_alpha(0.85),
        );
    }
    // Controls.
    let row = Rect::new(r.x, r.bottom() - controls_h, r.w, controls_h);
    transport(ui, track, row, main, p.on_surface, p.surface);
}

/// Wave: the player's app and name on top, the title beside a large play
/// button, and a wavy progress line between previous and next.
fn music_wave(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, _, container) = accent(ui, widget);
    let track = ui.state.media.clone();
    let track = track.as_ref();
    let radius = t.rounding.extra_large;
    let _ = radius;
    ambient_wash(ui, widget, card, 0.85);
    let (title, artist) = title_and_artist(track);
    let playing = track.is_some_and(|t| t.playing);
    // Top: the app's icon and name.
    let badge = 26.0;
    let app = track.map(|t| t.app.clone()).unwrap_or_default();
    let app_id = format!("shell:AppsFolder\\{app}");
    let app_name = ui.state.icons.name(&app_id).unwrap_or_else(|| {
        app.trim_end_matches(".exe")
            .rsplit(['\\', '!', '.'])
            .next()
            .unwrap_or_default()
            .to_string()
    });
    let b = Rect::new(r.x, r.y, badge, badge);
    if track.is_some() {
        ui.click(b, Action::OpenPlayer);
    }
    ui.p.circle(
        b.x + badge / 2.0,
        b.y + badge / 2.0,
        badge / 2.0,
        p.surface_container_highest,
    );
    match (!app.is_empty())
        .then(|| ui.state.icons.get(&app_id))
        .flatten()
    {
        Some(icon) => {
            ui.p.image_fit(state::image_key(&app_id), &icon, b.inset(4.0))
        }
        None => ui.p.icon(
            icons::MUSIC_NOTE,
            b.x + badge / 2.0,
            b.y + badge / 2.0,
            16.0,
            1.0,
            main,
        ),
    }
    if !app_name.is_empty() {
        let style = TextStyle::new(t.font.smaller).weight(600.0);
        let (w, _) = ui.p.measure(&app_name, style);
        let chip = Rect::new(r.right() - w - 20.0, r.y + 1.0, w + 20.0, badge - 2.0);
        ui.p.rect(chip, chip.h / 2.0, p.on_surface.with_alpha(0.08));
        ui.p.rect(
            chip.inset(0.5),
            chip.h / 2.0,
            Color::rgba(0.0, 0.0, 0.0, 0.0),
        );
        ui.p.text(&app_name, chip, style.center(), p.on_surface);
    }
    // Middle: title and artist beside the big play button.
    let bottom_h = 30.0;
    let mid = Rect::new(
        r.x,
        b.bottom() + t.spacing.small,
        r.w,
        r.bottom() - bottom_h - b.bottom() - t.spacing.medium,
    );
    let button = mid.h.clamp(34.0, 56.0);
    let play = Rect::new(
        mid.right() - button,
        mid.y + (mid.h - button) / 2.0,
        button,
        button,
    );
    if track.is_some_and(|t| t.toggle) {
        ui.p.rect(play, button * 0.32, container);
        ui.button(
            play,
            button * 0.32,
            p.on_primary_container,
            Action::Media(Control::PlayPause),
        );
        let (cx, cy) = play.center();
        ui.p.icon(
            if playing {
                icons::PAUSE
            } else {
                icons::PLAY_ARROW
            },
            cx,
            cy,
            button * 0.5,
            1.0,
            p.on_primary_container,
        );
    }
    let text_w = play.x - mid.x - t.spacing.medium;
    let line = t.font.large * 1.4;
    let cy = mid.y + mid.h / 2.0;
    ui.p.text(
        &title.to_uppercase(),
        Rect::new(mid.x, cy - line, text_w, line),
        TextStyle::new(t.font.large).weight(750.0),
        p.on_surface,
    );
    ui.p.text(
        &artist.to_uppercase(),
        Rect::new(mid.x, cy, text_w, line * 0.8),
        TextStyle::new(t.font.smaller).weight(500.0),
        p.on_surface_variant,
    );
    // Bottom: previous, the wave, next, shuffle, repeat.
    let row = Rect::new(r.x, r.bottom() - bottom_h, r.w, bottom_h);
    let s = bottom_h * 0.8;
    let (_, rcy) = row.center();
    let mut x = row.x;
    let prev = Rect::new(x, rcy - s / 2.0, s, s);
    if track.is_some_and(|t| t.previous) {
        ui.icon_button(
            prev,
            icons::SKIP_PREVIOUS,
            s * 0.75,
            1.0,
            None,
            p.on_surface,
            Action::Media(Control::Previous),
        );
    }
    x += s + 6.0;
    let toggles = usize::from(track.and_then(|t| t.shuffle).is_some())
        + usize::from(track.and_then(|t| t.repeat).is_some());
    let right_w = s * (1 + toggles) as f32 + 6.0 * (1 + toggles) as f32;
    let wave = Rect::new(x, rcy - 6.0, row.right() - right_w - x - 6.0, 12.0);
    let (position, duration) = position_of(track);
    let done = if duration > 0.0 {
        (position / duration).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let split = wave.x + wave.w * done;
    // Played: a gentle wave that drifts while playing; to come: flat.
    let phase = if playing { position * 5.0 } else { 0.0 };
    let mut last = (wave.x, rcy);
    let mut px = wave.x;
    while px < split {
        let nx = (px + 3.0).min(split);
        let ny = rcy + (nx / 7.0 + phase).sin() * 3.0;
        ui.p.line(last, (nx, ny), 2.4, main);
        last = (nx, ny);
        px = nx;
    }
    ui.p.line(
        (split, rcy),
        (wave.right(), rcy),
        2.4,
        p.on_surface.with_alpha(0.25),
    );
    ui.p.circle(split, rcy, 5.0, main);
    let mut x = wave.right() + 6.0;
    let next = Rect::new(x, rcy - s / 2.0, s, s);
    if track.is_some_and(|t| t.next) {
        ui.icon_button(
            next,
            icons::SKIP_NEXT,
            s * 0.75,
            1.0,
            None,
            p.on_surface,
            Action::Media(Control::Next),
        );
    }
    x += s + 6.0;
    if let Some(on) = track.and_then(|t| t.shuffle) {
        toggle_button(
            ui,
            Rect::new(x, rcy - s / 2.0, s, s),
            on,
            main,
            Action::Media(Control::Shuffle),
            Control::Shuffle,
            Repeat::Off,
        );
        x += s + 6.0;
    }
    if let Some(mode) = track.and_then(|t| t.repeat) {
        toggle_button(
            ui,
            Rect::new(x, rcy - s / 2.0, s, s),
            mode != Repeat::Off,
            main,
            Action::Media(Control::Repeat),
            Control::Repeat,
            mode,
        );
    }
}

// ---- Claude ----------------------------------------------------------------

/// Claude Code's tokens: today in large, the last five hours and the week,
/// and a bar for each of the last seven days.
fn claude(ui: &mut Ui, widget: &Widget, r: Rect) {
    use norbanner_shell::claude_usage::short;
    let t = *ui.t;
    let p = *ui.pal;
    let (main, _, _) = accent(ui, widget);
    // Header: the name and the model last used.
    let head = t.font.normal * 1.6;
    ui.p.icon(
        icons::TERMINAL,
        r.x + 9.0,
        r.y + head / 2.0,
        18.0,
        1.0,
        main,
    );
    ui.p.text(
        "Claude Code",
        Rect::new(r.x + 24.0, r.y, r.w * 0.6, head),
        TextStyle::new(t.font.normal).weight(650.0),
        p.on_surface,
    );
    let Some(usage) = ui.state.claude.clone() else {
        ui.p.text(
            crate::strings::word("reading"),
            Rect::new(r.x, r.y + head, r.w, r.h - head),
            TextStyle::new(t.font.normal).center(),
            p.on_surface_variant,
        );
        return;
    };
    if !usage.found {
        ui.p.text(
            crate::strings::word("no_claude"),
            Rect::new(r.x, r.y + head, r.w, r.h - head),
            TextStyle::new(t.font.normal).center().wrap(),
            p.on_surface_variant,
        );
        return;
    }
    let model = usage.model.trim_start_matches("claude-").to_string();
    if !model.is_empty() {
        let style = TextStyle::new(t.font.smaller).weight(600.0);
        let (w, _) = ui.p.measure(&model, style);
        let chip = Rect::new(r.right() - w - 16.0, r.y + 2.0, w + 16.0, head - 4.0);
        ui.p.rect(chip, chip.h / 2.0, main.with_alpha(0.18));
        ui.p.text(&model, chip, style.center(), main);
    }
    let body = Rect::new(
        r.x,
        r.y + head + t.spacing.small,
        r.w,
        r.h - head - t.spacing.small,
    );
    let chart_style = widget.style == "chart";
    let chart_w = if chart_style {
        body.w
    } else {
        (body.w * 0.42).min(150.0)
    };
    // Today, large.
    let numbers = Rect::new(
        body.x,
        body.y,
        if chart_style {
            body.w
        } else {
            body.w - chart_w - t.spacing.medium
        },
        if chart_style { body.h * 0.42 } else { body.h },
    );
    let big = (numbers.h * 0.42).clamp(18.0, 44.0);
    ui.p.text_gradient(
        &short(usage.today.all()),
        Rect::new(numbers.x, numbers.y, numbers.w, big * 1.2),
        TextStyle::new(big).weight(750.0),
        main,
        p.secondary,
    );
    ui.p.text(
        crate::strings::word("tokens_today"),
        Rect::new(
            numbers.x,
            numbers.y + big * 1.2,
            numbers.w,
            t.font.smaller * 1.5,
        ),
        TextStyle::new(t.font.smaller).weight(500.0),
        p.on_surface_variant,
    );
    // The last five hours and the week, one per line, the number in the
    // accent.
    let line_h = t.font.smaller * 1.5;
    let mut y = numbers.y + big * 1.2 + t.font.smaller * 1.6;
    for (key, n) in [
        ("last_5h", usage.five_hours.all()),
        ("week", usage.week.all()),
    ] {
        if y + line_h > numbers.bottom() + 1.0 {
            break;
        }
        let style = TextStyle::new(t.font.smaller);
        let label = crate::strings::word(key);
        let (lw, _) = ui.p.measure(label, style);
        ui.p.text(
            label,
            Rect::new(numbers.x, y, lw, line_h),
            style,
            p.on_surface_variant,
        );
        ui.p.text(
            &short(n),
            Rect::new(numbers.x + lw + 8.0, y, numbers.w - lw - 8.0, line_h),
            style.weight(650.0),
            p.on_surface,
        );
        y += line_h;
    }
    // Seven days of bars, today brightest.
    let chart = if chart_style {
        Rect::new(
            body.x,
            numbers.bottom() + t.spacing.small,
            body.w,
            body.bottom() - numbers.bottom() - t.spacing.small,
        )
    } else {
        Rect::new(body.right() - chart_w, body.y, chart_w, body.h)
    };
    let label_h = 14.0;
    let most = usage.days.iter().copied().max().unwrap_or(0).max(1) as f32;
    let slot = chart.w / 7.0;
    let first = (ui.state.clock.weekday + 1) % 7;
    for (i, &n) in usage.days.iter().enumerate() {
        let x = chart.x + slot * i as f32;
        let full = chart.h - label_h - 2.0;
        let h = (full * n as f32 / most).max(3.0);
        let bar = Rect::new(x + slot * 0.2, chart.y + full - h, slot * 0.6, h);
        let today = i == 6;
        ui.p.rect(
            bar,
            bar.w.min(6.0) / 2.0,
            if today { main } else { main.with_alpha(0.35) },
        );
        let wd = (first + i as u32) % 7;
        let name = format_date(2023, 1, 1 + wd, "ddd");
        let initial: String = name.chars().take(1).collect::<String>().to_uppercase();
        ui.p.text(
            &initial,
            Rect::new(x, chart.bottom() - label_h, slot, label_h),
            TextStyle::new(10.0)
                .center()
                .weight(if today { 700.0 } else { 400.0 }),
            if today {
                p.on_surface
            } else {
                p.on_surface_variant
            },
        );
    }
}

// ---- calendar ------------------------------------------------------------

fn month(ui: &mut Ui, widget: &Widget, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, on_main, _) = accent(ui, widget);
    let today = ui.state.clock;
    let header = (r.h * 0.13).max(t.font.normal * 1.8);
    ui.p.text(
        &capitalize(&format_date(today.year, today.month, 1, "MMMM yyyy")),
        Rect::new(r.x, r.y, r.w, header),
        TextStyle::new(header * 0.5).weight(600.0),
        main,
    );
    let first = state::first_weekday();
    let cell = r.w / 7.0;
    let mut y = r.y + header;
    let names_h = header * 0.75;
    for i in 0..7u32 {
        let wd = (first + i) % 7;
        let name = format_date(2023, 1, 1 + wd, "ddd");
        let short: String = name.chars().take(2).collect();
        ui.p.text(
            &short,
            Rect::new(r.x + cell * i as f32, y, cell, names_h),
            TextStyle::new(names_h * 0.5).weight(500.0).center(),
            if wd == 0 || wd == 6 {
                p.secondary
            } else {
                p.on_surface_variant
            },
        );
    }
    y += names_h;
    let rows = (r.bottom() - y) / 6.0;
    for (i, day) in calendar::grid(today.year, today.month, first)
        .iter()
        .enumerate()
    {
        let cell_rect = Rect::new(
            r.x + (i % 7) as f32 * cell,
            y + (i / 7) as f32 * rows,
            cell,
            rows,
        );
        let is_today = day.in_month && day.day == today.day;
        let mut colour = if day.in_month {
            p.on_surface
        } else {
            p.outline
        };
        if is_today {
            let (cx, cy) = cell_rect.center();
            ui.p.circle(cx, cy, cell.min(rows) * 0.46, main);
            colour = on_main;
        }
        ui.p.text(
            &day.day.to_string(),
            cell_rect,
            TextStyle::new((rows * 0.42).min(cell * 0.42))
                .center()
                .weight(if is_today { 650.0 } else { 400.0 }),
            colour,
        );
    }
}

// ---- notes ---------------------------------------------------------------

/// Notes in their style: paper (a band and the text), list (a ruled card
/// with a title and dotted items), sticky (a sticky note held by tape) or
/// terminal (a prompt in monospace). A click starts writing.
/// Width of a kept note's card in a notes widget's strip, and the gap
/// between cards.
pub const NOTE_CHIP: f32 = 104.0;
pub const NOTE_GAP: f32 = 6.0;
/// Height of that strip, with its divider.
const NOTE_STRIP: f32 = 40.0;

fn notes(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect, index: usize, view: DeskView) {
    let writing = view.note == Some(index);
    if !view.editing {
        ui.click(card, Action::Desk(Desk::WriteNote(index)));
    }
    // Below the note: the other kept notes, to open one, and a new one.
    let strip = (!view.editing && r.h > 110.0)
        .then(|| Rect::new(r.x, r.bottom() - NOTE_STRIP + 8.0, r.w, NOTE_STRIP - 8.0));
    let r = if strip.is_some() {
        Rect::new(r.x, r.y, r.w, r.h - NOTE_STRIP)
    } else {
        r
    };
    let empty = widget.text.is_empty() && !writing;
    let mut shown = widget.text.clone();
    if writing && view.caret {
        shown.push('▏');
    }
    match widget.style.as_str() {
        "list" => notes_list(ui, widget, card, r, &shown, empty),
        "sticky" => notes_sticky(ui, widget, card, r, &shown, empty),
        "terminal" => notes_terminal(ui, widget, r, &shown, empty),
        _ => notes_paper(ui, widget, r, &shown, empty),
    }
    if let Some(strip) = strip {
        note_strip(ui, widget, strip, index);
    }
}

/// The strip of kept notes under a note: a button for a new note, then
/// the others as cards that scroll sideways (the wheel). A card opens its
/// note here; its × deletes it for good.
fn note_strip(ui: &mut Ui, widget: &Widget, strip: Rect, index: usize) {
    let light = matches!(widget.style.as_str(), "list" | "sticky");
    let ink = if light {
        Color::rgba(0.22, 0.17, 0.12, 1.0)
    } else {
        ui.pal.on_surface
    };
    let (main, _, _) = accent(ui, widget);
    let h = strip.h;
    let radius = h * 0.3;
    ui.p.rect(
        Rect::new(strip.x, strip.y - 5.0, strip.w, 1.0),
        0.5,
        ink.with_alpha(0.12),
    );
    ui.scroll(strip, Action::Desk(Desk::ScrollNotes(index, 0)));
    let plus = Rect::new(strip.x, strip.y, h, h);
    ui.p.rect(plus, radius, main.with_alpha(0.2));
    ui.button(plus, radius, ink, Action::Desk(Desk::NewNote(index)));
    let (px, py) = plus.center();
    ui.p.icon(
        icons::ADD,
        px,
        py,
        h * 0.6,
        0.0,
        if light { ink } else { main },
    );
    let lane = Rect::new(
        plus.right() + NOTE_GAP,
        strip.y,
        strip.right() - plus.right() - NOTE_GAP,
        h,
    );
    let others: Vec<&crate::notes::Note> = ui
        .state
        .notes
        .list
        .iter()
        .filter(|n| n.id != widget.note)
        .collect();
    if others.is_empty() {
        ui.p.text(
            crate::strings::word("notes_none"),
            lane,
            TextStyle::new(h * 0.36),
            ink.with_alpha(0.45),
        );
        return;
    }
    let total = others.len() as f32 * (NOTE_CHIP + NOTE_GAP) - NOTE_GAP;
    let reach = (total - lane.w).max(0.0);
    let offset = ui
        .state
        .notes
        .scroll
        .get(&index)
        .copied()
        .unwrap_or(0.0)
        .min(reach);
    ui.p.clip(lane);
    for (k, note) in others.iter().enumerate() {
        let chip = Rect::new(
            lane.x + k as f32 * (NOTE_CHIP + NOTE_GAP) - offset,
            lane.y,
            NOTE_CHIP,
            h,
        );
        let left = chip.x.max(lane.x);
        let right = chip.right().min(lane.right());
        if right <= left {
            continue;
        }
        let shown = Rect::new(left, chip.y, right - left, h);
        let hovered = ui.hovered(shown);
        ui.p.rect(
            chip,
            radius,
            ink.with_alpha(if hovered { 0.14 } else { 0.08 }),
        );
        ui.click(shown, Action::Desk(Desk::OpenNote(index, note.id)));
        let room = if hovered { h * 0.75 } else { h * 0.3 };
        ui.p.text(
            &crate::notes::title(&note.text),
            Rect::new(chip.x + h * 0.3, chip.y, chip.w - h * 0.3 - room, h),
            TextStyle::new(h * 0.36).weight(500.0),
            ink.with_alpha(0.85),
        );
        if hovered {
            let side = h * 0.5;
            let close = Rect::new(
                chip.right() - side - h * 0.2,
                chip.y + (h - side) / 2.0,
                side,
                side,
            );
            if close.x >= lane.x && close.right() <= lane.right() {
                ui.icon_button(
                    close,
                    icons::CLOSE,
                    side * 0.75,
                    0.0,
                    None,
                    ink,
                    Action::Desk(Desk::DeleteNote(note.id)),
                );
            }
        }
    }
    ui.p.unclip();
    // Hints that there is more to either side.
    let fade = ink.with_alpha(0.5);
    if offset > 0.5 {
        ui.p.icon(
            icons::CHEVRON_LEFT,
            lane.x + 6.0,
            lane.y + h / 2.0,
            h * 0.5,
            0.0,
            fade,
        );
    }
    if offset < reach - 0.5 {
        ui.p.icon(
            icons::CHEVRON_RIGHT,
            lane.right() - 6.0,
            lane.y + h / 2.0,
            h * 0.5,
            0.0,
            fade,
        );
    }
}

/// The note's own font, or `fallback` when none was chosen.
fn note_face<'a>(widget: &'a Widget, fallback: &'a str) -> &'a str {
    if widget.font.is_empty() {
        fallback
    } else {
        &widget.font
    }
}

fn notes_paper(ui: &mut Ui, widget: &Widget, r: Rect, shown: &str, empty: bool) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, _, _) = accent(ui, widget);
    // A coloured band on top, like a sticky note's.
    ui.p.rect(Rect::new(r.x, r.y, r.w.min(48.0), 4.0), 2.0, main);
    let area = Rect::new(r.x, r.y + t.spacing.medium, r.w, r.h - t.spacing.medium);
    let style = TextStyle::new(t.font.normal * 1.1)
        .wrap()
        .face(&widget.font);
    if empty {
        ui.p.text(
            text().notes_hint,
            area,
            style,
            p.on_surface_variant.with_alpha(0.7),
        );
    } else {
        ui.p.text(shown, area, style, p.on_surface);
    }
}

/// List: a cream card, the first line as its title and the rest as items
/// on ruled lines, each with a dot.
fn notes_list(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect, shown: &str, empty: bool) {
    let t = *ui.t;
    let (main, _, _) = accent(ui, widget);
    let radius = t.rounding.extra_large;
    let paper = Color::rgba(0.995, 0.965, 0.885, 0.97);
    let ink = Color::rgba(0.33, 0.23, 0.15, 1.0);
    ui.p.glow(card, radius, Color::rgba(0.0, 0.0, 0.0, 0.3), 10.0);
    ui.p.rect(card, radius, paper);
    let face = note_face(widget, "Ink Free");
    let title_style = TextStyle::new(t.font.normal * 1.3).weight(700.0).face(face);
    let item_style = TextStyle::new(t.font.normal * 1.12)
        .weight(500.0)
        .face(face);
    let rule = ink.with_alpha(0.12);
    let mut lines = shown.lines();
    let title = if empty {
        text().notes_hint.to_string()
    } else {
        lines.next().unwrap_or_default().to_string()
    };
    let title_h = t.font.normal * 1.3 * 1.6;
    ui.p.text(
        &title,
        Rect::new(r.x, r.y, r.w, title_h),
        title_style,
        if empty {
            ink.with_alpha(0.5)
        } else {
            ink.mix(main, 0.3)
        },
    );
    let mut y = r.y + title_h;
    ui.p.line((card.x, y), (card.right(), y), 1.0, rule);
    let lh = t.font.normal * 1.12 * 1.7;
    // The rest: the items, then empty ruled lines down the card.
    let mut items = lines.map(|l| {
        let l = l.trim_start();
        let bare = l
            .strip_prefix("- ")
            .or_else(|| l.strip_prefix("* "))
            .or_else(|| l.strip_prefix("• "))
            .or_else(|| l.strip_prefix("· "))
            .unwrap_or(l);
        if bare.is_empty() {
            String::new()
        } else {
            format!("· {bare}")
        }
    });
    while y + lh <= r.bottom() + t.padding.large * 0.5 {
        if let Some(item) = items.next() {
            ui.p.text(&item, Rect::new(r.x, y, r.w, lh), item_style, ink);
        }
        y += lh;
        ui.p.line((card.x, y), (card.right(), y), 1.0, rule);
    }
}

/// Sticky: a sticky note in the widget's colour, a little askew, held by a
/// strip of tape, with the text in a hand.
fn notes_sticky(ui: &mut Ui, widget: &Widget, card: Rect, r: Rect, shown: &str, empty: bool) {
    let t = *ui.t;
    let (main, _, _) = accent(ui, widget);
    let paper = main
        .mix(Color::rgba(1.0, 0.98, 0.9, 1.0), 0.55)
        .with_alpha(1.0);
    let ink = Color::rgba(0.12, 0.1, 0.08, 0.9);
    let (cx, cy) = card.center();
    let face = note_face(widget, "Ink Free").to_string();
    let hint = text().notes_hint;
    ui.p.rotated(-2.0, cx, cy, |painter| {
        painter.glow(
            Rect::new(card.x + 6.0, card.y + 10.0, card.w - 12.0, card.h - 8.0),
            6.0,
            Color::rgba(0.0, 0.0, 0.0, 0.4),
            12.0,
        );
        painter.rect(card, 6.0, paper);
        // A darker fold towards the foot.
        painter.rect_vgradient(
            Rect::new(card.x, card.bottom() - card.h * 0.3, card.w, card.h * 0.3),
            6.0,
            Color::rgba(0.0, 0.0, 0.0, 0.0),
            Color::rgba(0.0, 0.0, 0.0, 0.08),
        );
        // The tape.
        let tape = Rect::new(cx - 38.0, card.y - 9.0, 76.0, 20.0);
        painter.rect(tape, 2.0, Color::rgba(1.0, 1.0, 1.0, 0.45));
        painter.rect(tape.inset(1.0), 2.0, Color::rgba(0.9, 0.9, 0.85, 0.2));
        let area = Rect::new(r.x, r.y + t.spacing.medium, r.w, r.h - t.spacing.medium);
        let style = TextStyle::new(t.font.normal * 1.25)
            .weight(500.0)
            .face(&face)
            .wrap();
        if empty {
            painter.text(hint, area, style, ink.with_alpha(0.45));
        } else {
            painter.text(shown, area, style, ink);
        }
    });
}

/// Terminal: a title bar with three lights and each line after a prompt,
/// in monospace.
fn notes_terminal(ui: &mut Ui, widget: &Widget, r: Rect, shown: &str, empty: bool) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, _, _) = accent(ui, widget);
    let dot = 5.0;
    let bar_cy = r.y + dot + 1.0;
    for (k, c) in [
        Color::rgba(1.0, 0.37, 0.34, 1.0),
        Color::rgba(1.0, 0.74, 0.18, 1.0),
        Color::rgba(0.16, 0.78, 0.25, 1.0),
    ]
    .into_iter()
    .enumerate()
    {
        ui.p.circle(r.x + dot + k as f32 * (dot * 2.0 + 6.0), bar_cy, dot, c);
    }
    let small = TextStyle::new(t.font.smaller).mono().face(&widget.font);
    let label = "notes.txt";
    let (lw, _) = ui.p.measure(label, small);
    ui.p.text(
        label,
        Rect::new(
            r.x + (r.w - lw) / 2.0,
            bar_cy - t.font.smaller * 0.7,
            lw,
            t.font.smaller * 1.4,
        ),
        small,
        p.on_surface_variant,
    );
    let style = TextStyle::new(t.font.normal).mono().face(&widget.font);
    let lh = t.font.normal * 1.6;
    let (pw, _) = ui.p.measure("> ", style);
    let mut y = r.y + dot * 2.0 + t.spacing.medium;
    let lines: Vec<String> = if empty {
        vec![String::new()]
    } else {
        shown
            .replace('▏', "█")
            .lines()
            .map(str::to_string)
            .collect()
    };
    for line in &lines {
        if y + lh > r.bottom() + 2.0 {
            break;
        }
        ui.p.text(">", Rect::new(r.x, y, pw, lh), style.weight(700.0), main);
        if empty {
            ui.p.text(
                text().notes_hint,
                Rect::new(r.x + pw, y, r.w - pw, lh),
                style,
                p.on_surface_variant.with_alpha(0.6),
            );
        } else {
            ui.p.text(
                line,
                Rect::new(r.x + pw, y, r.w - pw, lh),
                style,
                p.on_surface,
            );
        }
        y += lh;
    }
}

// ---- system --------------------------------------------------------------

/// How loud the spectrum is at `u` (0–1, low to high), between bands.
fn band_at(bands: &[f32], u: f32) -> f32 {
    let x = u.clamp(0.0, 1.0) * (bands.len() - 1) as f32;
    let i = x.floor() as usize;
    let j = (i + 1).min(bands.len() - 1);
    bands[i] + (bands[j] - bands[i]) * (x - i as f32)
}

/// The audio visualizer: the sound playing (whatever plays it) as bars,
/// a wave, a ring, liquid, a few pills or a pulse. In the cover's colour
/// unless the user picked another; it breathes quietly in silence.
fn visualizer(ui: &mut Ui, widget: &Widget, r: Rect) {
    let sound = ui.state.spectrum;
    let clock = anim_time(ui.now);
    let (picked, _, _) = accent(ui, widget);
    let main = if widget.color == "primary" {
        ui.state.cover_color.unwrap_or(picked)
    } else {
        picked
    };
    let light = main.mix(Color::rgba(1.0, 1.0, 1.0, 1.0), 0.35);
    let quiet = sound.level < 0.01;
    let level = |u: f32| -> f32 {
        let idle = if quiet {
            0.05 + 0.035 * (clock * 1.7 + u * 9.0).sin()
        } else {
            0.0
        };
        band_at(&sound.bands, u).max(idle).clamp(0.0, 1.0)
    };
    let (cx, cy) = r.center();
    let side = r.w.min(r.h);
    match widget.style.as_str() {
        "wave" => {
            let n = sound.wave.len();
            let peak = sound.wave.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            let gain = 1.0 / peak.max(0.25);
            let amp = r.h * 0.42;
            let points: Vec<(f32, f32)> = (0..n)
                .map(|i| {
                    let u = i as f32 / (n - 1) as f32;
                    let edge = (u * PI).sin();
                    let s = if quiet {
                        0.06 * (u * TAU * 2.0 + clock * 2.0).sin()
                    } else {
                        sound.wave[i] * gain
                    };
                    (r.x + r.w * u, cy - s * amp * edge)
                })
                .collect();
            let echo: Vec<(f32, f32)> = points
                .iter()
                .map(|&(x, y)| (x, cy + (cy - y) * 0.5))
                .collect();
            ui.p.polyline(&echo, 1.4, main.with_alpha(0.35));
            ui.p.polyline(&points, 7.0, main.with_alpha(0.18));
            ui.p.polyline(&points, 2.2, light);
        }
        "circle" => {
            let base = side * 0.26 * (1.0 + sound.beat * 0.08);
            let reach = side * 0.22;
            let n = 72;
            let width = (TAU * base / n as f32 * 0.55).max(1.5);
            ui.p.radial(
                cx,
                cy,
                base,
                &[
                    (0.0, main.with_alpha(0.2 + 0.3 * sound.beat)),
                    (1.0, main.with_alpha(0.0)),
                ],
            );
            for i in 0..n {
                let u = i as f32 / n as f32;
                // Mirrored: the low end at the top, the highs meet below.
                let at = if u < 0.5 { u * 2.0 } else { (1.0 - u) * 2.0 };
                let v = level(at);
                let a = -PI / 2.0 + u * TAU;
                let (c, s) = (a.cos(), a.sin());
                let far = base + 2.0 + v * reach;
                ui.p.line(
                    (cx + c * base, cy + s * base),
                    (cx + c * far, cy + s * far),
                    width,
                    main.mix(light, v),
                );
            }
            ui.p.outline(
                Rect::new(cx - base, cy - base, base * 2.0, base * 2.0),
                base,
                1.5,
                light.with_alpha(0.6),
            );
        }
        "fluid" => {
            let layers = [
                (main, 0.5, 0.0),
                (light, 0.35, 1.7),
                (ui.pal.tertiary.mix(main, 0.5), 0.28, 3.1),
            ];
            for (k, (colour, alpha, phase)) in layers.into_iter().enumerate() {
                let k = k as f32;
                let steps = 40;
                let mut points: Vec<(f32, f32)> = (0..=steps)
                    .map(|i| {
                        let u = i as f32 / steps as f32;
                        let swell =
                            (u * TAU * (1.2 + k * 0.4) + clock * (0.9 + k * 0.35) + phase).sin();
                        let h = r.h
                            * (0.16 + 0.5 * level(u) + 0.07 * swell + 0.08 * sound.beat)
                            * (1.0 - k * 0.18);
                        (r.x + r.w * u, r.bottom() - h.max(4.0))
                    })
                    .collect();
                points.push((r.right(), r.bottom()));
                points.push((r.x, r.bottom()));
                ui.p.shape(
                    &points,
                    colour.with_alpha(alpha),
                    colour.with_alpha(alpha * 0.15),
                    None,
                );
            }
        }
        "minimal" => {
            let n = 5;
            let bw = (r.h * 0.13).clamp(5.0, 14.0);
            let gap = bw * 0.8;
            let total = n as f32 * bw + (n - 1) as f32 * gap;
            for i in 0..n {
                let v = level((i as f32 + 0.5) / n as f32 * 0.8);
                let h = (bw + v * r.h * 0.8).min(r.h);
                let x = cx - total / 2.0 + i as f32 * (bw + gap);
                ui.p.rect(
                    Rect::new(x, cy - h / 2.0, bw, h),
                    bw / 2.0,
                    main.mix(light, v),
                );
            }
        }
        "pulse" => {
            let base = side * 0.17;
            let beat = sound.beat;
            ui.p.radial(
                cx,
                cy,
                side * 0.5 * (0.7 + 0.3 * beat),
                &[
                    (0.0, main.with_alpha(0.35 + 0.3 * beat)),
                    (1.0, main.with_alpha(0.0)),
                ],
            );
            for k in 0..3 {
                let phase = (clock * 0.8 + k as f32 / 3.0).fract();
                let radius = base + phase * side * 0.32;
                ui.p.outline(
                    Rect::new(cx - radius, cy - radius, radius * 2.0, radius * 2.0),
                    radius,
                    1.5,
                    light.with_alpha((1.0 - phase) * (0.2 + 0.5 * sound.level)),
                );
            }
            ui.p.circle(cx, cy, base * (1.0 + 0.35 * beat), light);
            ui.p.circle(cx, cy, base * 0.55 * (1.0 + 0.2 * beat), main);
        }
        _ => {
            let n = ((r.w / 11.0) as usize).clamp(12, 40);
            let slot = r.w / n as f32;
            let bw = (slot * 0.62).max(2.0);
            for i in 0..n {
                let v = level((i as f32 + 0.5) / n as f32);
                let h = (v * r.h).max(bw.min(6.0));
                let x = r.x + slot * i as f32 + (slot - bw) / 2.0;
                ui.p.rect_vgradient(
                    Rect::new(x, r.bottom() - h, bw, h),
                    bw / 2.0,
                    light,
                    main.with_alpha(0.55),
                );
            }
        }
    }
}

fn system(ui: &mut Ui, widget: &Widget, r: Rect) {
    let t = *ui.t;
    let p = *ui.pal;
    let (main, _, _) = accent(ui, widget);
    let usage = ui.state.usage;
    let s = text();
    let meters = [
        (s.cpu.to_string(), usage.cpu, String::new(), main),
        (
            s.memory.to_string(),
            usage.memory(),
            format_bytes(usage.memory_used),
            p.secondary,
        ),
        (
            s.storage.to_string(),
            usage.disk(),
            format_bytes(usage.disk_used),
            p.tertiary,
        ),
    ];
    if widget.style == "bars" {
        let row = r.h / 3.0;
        for (i, (label, value, detail, colour)) in meters.into_iter().enumerate() {
            let y = r.y + row * i as f32;
            let label_h = t.font.normal * 1.5;
            ui.p.text(
                &label,
                Rect::new(r.x, y, r.w * 0.5, label_h),
                TextStyle::new(t.font.normal).weight(500.0),
                p.on_surface,
            );
            let right = format!("{}%  {detail}", (value * 100.0).round() as u32);
            ui.p.text(
                right.trim_end(),
                Rect::new(r.x + r.w * 0.4, y, r.w * 0.6, label_h),
                TextStyle::new(t.font.smaller),
                p.on_surface_variant,
            );
            let bar = Rect::new(r.x, y + label_h, r.w, (row - label_h) * 0.45);
            ui.p.rect(bar, bar.h / 2.0, p.surface_container_highest);
            ui.p.rect(
                Rect::new(
                    bar.x,
                    bar.y,
                    (bar.w * value.clamp(0.0, 1.0)).max(bar.h),
                    bar.h,
                ),
                bar.h / 2.0,
                colour,
            );
        }
        return;
    }
    let column = r.w / 3.0;
    let ring = (column * 0.38).min(r.h * 0.32);
    let width = (ring * 0.18).max(4.0);
    for (i, (label, value, _, colour)) in meters.into_iter().enumerate() {
        let cx = r.x + column * (i as f32 + 0.5);
        let cy = r.y + r.h * 0.42;
        ui.p.arc(
            cx,
            cy,
            ring,
            PI * 1.25,
            PI * 1.5,
            width,
            p.surface_container_highest,
        );
        ui.p.arc(
            cx,
            cy,
            ring,
            PI * 1.25,
            PI * 1.5 * value.clamp(0.0, 1.0),
            width,
            colour,
        );
        ui.p.text(
            &format!("{}%", (value * 100.0).round() as u32),
            Rect::new(cx - ring, cy - ring * 0.5, ring * 2.0, ring),
            TextStyle::new(ring * 0.45).weight(600.0).center(),
            p.on_surface,
        );
        ui.p.text(
            &label,
            Rect::new(
                cx - column / 2.0,
                cy + ring * 1.05,
                column,
                t.font.normal * 1.5,
            ),
            TextStyle::new(t.font.smaller).weight(500.0).center(),
            p.on_surface_variant,
        );
    }
}

// ---- edit mode -----------------------------------------------------------

fn grid(ui: &mut Ui, bounds: Rect) {
    // Thousands of dots each frame made editing stutter: they are drawn
    // once into a picture (at the screen's real pixels) and that is shown.
    let dot = ui.pal.on_surface.with_alpha(0.12);
    let scale = ui.p.dpi_scale();
    let (w, h) = (
        (bounds.w * scale).ceil() as u32,
        (bounds.h * scale).ceil() as u32,
    );
    let name = format!("edit-grid:{w}x{h}:{}:{scale}", dot.hex());
    let image = GRID_PICTURE.with(|cell| {
        let mut cell = cell.borrow_mut();
        match cell.as_ref() {
            Some((made, image)) if *made == name => image.clone(),
            _ => {
                let image = std::sync::Arc::new(grid_picture(w, h, scale, dot));
                *cell = Some((name.clone(), image.clone()));
                image
            }
        }
    });
    ui.p.image(state::image_key(&name), &image, bounds, 0.0);
}

thread_local! {
    /// The editor's grid as a picture, and what it was made for.
    static GRID_PICTURE: std::cell::RefCell<Option<(String, std::sync::Arc<norbanner_shell::icons::IconImage>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The editor's dots, `w`×`h` pixels at `scale`, in `dot`'s colour.
fn grid_picture(w: u32, h: u32, scale: f32, dot: Color) -> norbanner_shell::icons::IconImage {
    let mut bgra = vec![0u8; w as usize * h as usize * 4];
    let step = GRID * 4.0 * scale;
    let radius = 1.2 * scale;
    let mut y = step;
    while y < h as f32 {
        let mut x = step;
        while x < w as f32 {
            let (x0, x1) = (
                (x - radius - 1.0).max(0.0) as u32,
                ((x + radius + 1.0) as u32).min(w),
            );
            let (y0, y1) = (
                (y - radius - 1.0).max(0.0) as u32,
                ((y + radius + 1.0) as u32).min(h),
            );
            for py in y0..y1 {
                for px in x0..x1 {
                    let d = ((px as f32 + 0.5 - x).powi(2) + (py as f32 + 0.5 - y).powi(2)).sqrt();
                    let cover = (radius + 0.5 - d).clamp(0.0, 1.0);
                    if cover <= 0.0 {
                        continue;
                    }
                    let a = dot.a * cover;
                    let o = (py as usize * w as usize + px as usize) * 4;
                    // Premultiplied.
                    bgra[o] = (dot.b * a * 255.0) as u8;
                    bgra[o + 1] = (dot.g * a * 255.0) as u8;
                    bgra[o + 2] = (dot.r * a * 255.0) as u8;
                    bgra[o + 3] = (a * 255.0) as u8;
                }
            }
            x += step;
        }
        y += step;
    }
    norbanner_shell::icons::IconImage {
        width: w,
        height: h,
        bgra,
    }
}

/// Size of the resize grip in the bottom-right corner.
pub fn grip(r: Rect) -> Rect {
    Rect::new(r.right() - 22.0, r.bottom() - 22.0, 22.0, 22.0)
}

fn handles(ui: &mut Ui, r: Rect, focused: bool) {
    let p = *ui.pal;
    let radius = ui.t.rounding.extra_large;
    if focused {
        // Chosen: lit in the accent, with the corner to resize it.
        ui.p.glow(r, radius, p.primary.with_alpha(0.45), 12.0);
        ui.p.outline(r.inset(-3.0), radius + 3.0, 2.0, p.primary);
        let g = grip(r);
        let (cx, cy) = (g.right() - 6.0, g.bottom() - 6.0);
        ui.p.circle(cx, cy, 9.0, p.primary);
        ui.p.line(
            (cx - 3.5, cy + 1.5),
            (cx + 1.5, cy - 3.5),
            1.6,
            p.on_primary,
        );
        ui.p.line(
            (cx - 0.5, cy + 3.0),
            (cx + 3.0, cy - 0.5),
            1.6,
            p.on_primary,
        );
    } else {
        ui.p.outline(
            r.inset(-2.0),
            radius + 2.0,
            1.2,
            Color::rgba(1.0, 1.0, 1.0, 0.35),
        );
        if ui.hovered(r) {
            ui.p.rect(r, radius, Color::rgba(1.0, 1.0, 1.0, 0.06));
        }
    }
}

/// A colour's lightness, 0–1.
fn luma(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

/// How light the wallpaper is under `r` (0 dark – 1 light), from its
/// blurred copy.
fn backdrop_luma(ui: &Ui, bounds: Rect, r: Rect) -> Option<f32> {
    let (_, image) = ui.state.backdrop.clone()?;
    let (iw, ih) = (image.width as f32, image.height as f32);
    if iw < 1.0 || ih < 1.0 {
        return None;
    }
    let scale = (bounds.w / iw).max(bounds.h / ih);
    let ox = bounds.x + (bounds.w - iw * scale) / 2.0;
    let oy = bounds.y + (bounds.h - ih * scale) / 2.0;
    let mut total = 0.0;
    let mut n = 0.0;
    for sy in 0..5 {
        for sx in 0..5 {
            let x = r.x + r.w * (sx as f32 + 0.5) / 5.0;
            let y = r.y + r.h * (sy as f32 + 0.5) / 5.0;
            let px = (((x - ox) / scale) as usize).min(image.width as usize - 1);
            let py = (((y - oy) / scale) as usize).min(image.height as usize - 1);
            let o = (py * image.width as usize + px) * 4;
            if let Some(p) = image.bgra.get(o..o + 3) {
                let (b, g, rr) = (f32::from(p[0]), f32::from(p[1]), f32::from(p[2]));
                total += (0.2126 * rr + 0.7152 * g + 0.0722 * b) / 255.0;
                n += 1.0;
            }
        }
    }
    (n > 0.0).then(|| total / n)
}

/// The palette a widget is drawn with: the theme's over its own card; on
/// the bare wallpaper (no card, or clear liquid glass), whichever of the
/// light and dark palettes reads over what lies behind it.
fn palette_for(
    ui: &Ui,
    widget: &Widget,
    bounds: Rect,
    r: Rect,
    palettes: (Palette, Palette, bool),
) -> Palette {
    let (theme, other, dark) = palettes;
    let (dark_p, light_p) = if dark { (theme, other) } else { (other, theme) };
    let on_wallpaper = matches!(widget.background.as_str(), "none" | "liquid");
    if widget.kind == "lyrics" && widget.style == "beautiful" && !on_wallpaper {
        // Beautiful lyrics darken their card: light letters always.
        return dark_p;
    }
    if !on_wallpaper {
        return theme;
    }
    // What moves under it may be anything: the glass's veil is the theme's,
    // and with no card the letters are light, as the icons' names.
    if !crate::ui::still_wallpaper(ui.config, ui.state) {
        return if widget.background == "liquid" {
            theme
        } else {
            dark_p
        };
    }
    match backdrop_luma(ui, bounds, r) {
        Some(l) if l < 0.55 => dark_p,
        Some(_) => light_p,
        None => theme,
    }
}

/// The bar of buttons that adds widgets and ends editing: liquid glass,
/// each kind with its icon.
/// The editor's toolbar, at the bottom of the part of the screen the bar
/// and frame leave free (above a bottom bar, not under it).
fn toolbar(ui: &mut Ui, bounds: Rect, safe: Rect, screen: u32) -> Rect {
    let p = *ui.pal;
    let s = text();
    let kinds: [(&str, char); 8] = [
        (s.w_clock, icons::SCHEDULE),
        (s.w_music, icons::MUSIC_NOTE),
        (crate::strings::word("lyrics"), icons::CHAT),
        (s.w_calendar, icons::APPS),
        (s.w_notes, icons::CONTENT_PASTE),
        (s.w_system, icons::MEMORY),
        ("Claude", icons::TERMINAL),
        (crate::strings::word("visualizer"), icons::GRAPHIC_EQ),
    ];
    let style = TextStyle::new(13.0).weight(600.0);
    let chip_h = 40.0;
    let mut widths: Vec<f32> = kinds
        .iter()
        .map(|(name, _)| ui.p.measure(name, style).0 + 46.0)
        .collect();
    widths.push(ui.p.measure(s.desk_done, style).0 + 36.0);
    let gap = 8.0;
    let around = gap * (widths.len() as f32 - 1.0) + 20.0;
    // On a narrow screen only the icons stay.
    let named = widths.iter().sum::<f32>() + around <= safe.w - 16.0;
    if !named {
        widths[..kinds.len()].fill(chip_h);
    }
    let total: f32 = widths.iter().sum::<f32>() + around;
    let bar = Rect::new(
        safe.x + (safe.w - total) / 2.0,
        safe.bottom() - chip_h - 20.0 - 24.0,
        total,
        chip_h + 20.0,
    );
    ui.p.glow(bar, bar.h / 2.0, Color::rgba(0.0, 0.0, 0.0, 0.4), 16.0);
    liquid_glass(ui, bar, bar.h / 2.0, bounds);
    ui.p.rect(bar, bar.h / 2.0, p.surface_container.fade(0.6));
    let mut x = bar.x + 10.0;
    for (i, (name, glyph)) in kinds.iter().enumerate() {
        let chip = Rect::new(x, bar.y + 10.0, widths[i], chip_h);
        ui.p.rect(chip, chip_h / 2.0, p.on_surface.with_alpha(0.08));
        ui.button(
            chip,
            chip_h / 2.0,
            p.on_surface,
            Action::Desk(Desk::Add(KINDS[i].to_string(), screen)),
        );
        ui.p.icon(
            *glyph,
            chip.x + 20.0,
            chip.y + chip_h / 2.0,
            18.0,
            1.0,
            p.primary,
        );
        if named {
            ui.p.text(
                name,
                Rect::new(chip.x + 34.0, chip.y, widths[i] - 40.0, chip_h),
                style,
                p.on_surface,
            );
        }
        x += widths[i] + gap;
    }
    let done = Rect::new(x, bar.y + 10.0, widths[kinds.len()], chip_h);
    ui.p.glow(done, chip_h / 2.0, p.primary.with_alpha(0.4), 8.0);
    ui.p.rect(done, chip_h / 2.0, p.primary);
    ui.button(
        done,
        chip_h / 2.0,
        p.on_primary,
        Action::Desk(Desk::Edit(false)),
    );
    ui.p.text(s.desk_done, done, style.center(), p.on_primary);
    bar
}

/// Whether `r` comes closer than a small gap to any of `others`: widgets
/// never sit on top of each other.
pub fn overlaps(r: Rect, others: &[Rect]) -> bool {
    let gap = GRID / 2.0;
    others.iter().any(|o| {
        r.x < o.right() + gap
            && r.right() + gap > o.x
            && r.y < o.bottom() + gap
            && r.bottom() + gap > o.y
    })
}

/// The place nearest `want` (same size, inside `bounds`) that touches none
/// of `others`, searched outwards on the grid.
pub fn free_spot(want: Rect, bounds: Rect, others: &[Rect]) -> Option<Rect> {
    let fit = |x: f32, y: f32| {
        Rect::new(
            x.clamp(bounds.x, (bounds.right() - want.w).max(bounds.x)),
            y.clamp(bounds.y, (bounds.bottom() - want.h).max(bounds.y)),
            want.w,
            want.h,
        )
    };
    let first = fit(want.x, want.y);
    if !overlaps(first, others) {
        return Some(first);
    }
    let step = GRID * 2.0;
    let rings = (bounds.w.max(bounds.h) / step).ceil() as i32;
    for k in 1..=rings {
        let mut best: Option<(f32, Rect)> = None;
        for dx in -k..=k {
            for dy in -k..=k {
                if dx.abs() != k && dy.abs() != k {
                    continue;
                }
                let r = fit(want.x + dx as f32 * step, want.y + dy as f32 * step);
                if overlaps(r, others) {
                    continue;
                }
                let d = (r.x - want.x).powi(2) + (r.y - want.y).powi(2);
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, r));
                }
            }
        }
        if let Some((_, r)) = best {
            return Some(r);
        }
    }
    None
}

/// Cells of a `cols`×`rows` icon grid that widgets cover: icons never sit
/// behind a widget. Cells are numbered column by column.
pub fn blocked_cells(
    origin: (f32, f32),
    cols: u32,
    rows: u32,
    widgets: &[Rect],
    cell_size: (f32, f32),
) -> Vec<bool> {
    let mut blocked = vec![false; (cols * rows) as usize];
    let scale = cell_size.0 / CELL.0;
    for c in 0..cols {
        for r in 0..rows {
            let cell = Rect::new(
                origin.0 + c as f32 * cell_size.0,
                origin.1 + r as f32 * cell_size.1,
                cell_size.0,
                cell_size.1,
            )
            .inset(6.0 * scale);
            blocked[(c * rows + r) as usize] = widgets.iter().any(|w| {
                cell.x < w.right()
                    && cell.right() > w.x
                    && cell.y < w.bottom()
                    && cell.bottom() > w.y
            });
        }
    }
    blocked
}

/// The free cell nearest `want` (column, row), if any.
pub fn nearest_free(want: (u32, u32), rows: u32, free: &[bool]) -> Option<(u32, u32)> {
    (0..free.len() as u32)
        .filter(|&n| free[n as usize])
        .map(|n| (n / rows, n % rows))
        .min_by_key(|&(c, r)| {
            let dc = i64::from(c) - i64::from(want.0);
            let dr = i64::from(r) - i64::from(want.1);
            // Prefer staying in the same column, as a list would.
            dc * dc * 4 + dr * dr
        })
}

/// Where each icon goes: its saved cell when free; else, if it had one,
/// the free cell nearest it (a widget took its place); else the first free
/// cell, column by column as Windows fills them.
pub fn place_icons(
    cols: u32,
    rows: u32,
    blocked: &[bool],
    saved: &[Option<(u32, u32)>],
) -> Vec<Option<(u32, u32)>> {
    let mut free: Vec<bool> = blocked.iter().map(|b| !b).collect();
    let mut cells: Vec<Option<(u32, u32)>> = vec![None; saved.len()];
    let fits = |c: u32, r: u32| c < cols && r < rows;
    for (i, cell) in saved.iter().enumerate() {
        if let Some((c, r)) = *cell
            && fits(c, r)
            && free[(c * rows + r) as usize]
        {
            free[(c * rows + r) as usize] = false;
            cells[i] = Some((c, r));
        }
    }
    for (i, cell) in saved.iter().enumerate() {
        if cells[i].is_some() {
            continue;
        }
        let spot = match *cell {
            Some((c, r)) => nearest_free((c.min(cols - 1), r.min(rows - 1)), rows, &free),
            None => (0..free.len() as u32)
                .find(|&n| free[n as usize])
                .map(|n| (n / rows, n % rows)),
        };
        if let Some((c, r)) = spot {
            free[(c * rows + r) as usize] = false;
            cells[i] = Some((c, r));
        }
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_keep_out_of_widgets() {
        // A 3×3 grid; a widget covers the middle column.
        let widget = Rect::new(CELL.0, 0.0, CELL.0, CELL.1 * 3.0);
        let blocked = blocked_cells((0.0, 0.0), 3, 3, &[widget], CELL);
        assert_eq!(
            blocked,
            [false, false, false, true, true, true, false, false, false]
        );
        // One icon saved in the middle column moves next to it; one saved
        // freely stays; a new one takes the first free cell.
        let cells = place_icons(3, 3, &blocked, &[Some((1, 1)), Some((2, 2)), None]);
        assert_eq!(cells[1], Some((2, 2)));
        assert!(matches!(cells[0], Some((c, 1)) if c != 1));
        assert_eq!(cells[2], Some((0, 0)));
    }

    #[test]
    fn icon_cells_scale_with_the_selected_size() {
        let size = 32;
        let scale = icon_scale(size);
        let cell = icon_cell(size);

        assert!(
            (cell.0 / CELL.0 - scale).abs() < 0.0001 && (cell.1 / CELL.1 - scale).abs() < 0.0001
        );
    }

    #[test]
    fn icon_labels_keep_a_legible_minimum_size() {
        assert_eq!(icon_label_font_size(16), 9.0);
    }

    #[test]
    fn category_controls_keep_their_minimum_size() {
        assert_eq!(category_scale(16), 0.75);
        assert_eq!(category_hit_scale(16), 1.0);
    }

    #[test]
    fn widgets_find_room_beside_each_other() {
        let bounds = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let other = Rect::new(100.0, 100.0, 300.0, 150.0);
        let want = Rect::new(150.0, 120.0, 200.0, 100.0);
        assert!(overlaps(want, &[other]));
        let spot = free_spot(want, bounds, &[other]);
        assert!(spot.is_some_and(|spot| !overlaps(spot, &[other])
            && spot.right() <= bounds.right()
            && spot.bottom() <= bounds.bottom()));
        // Already free: it stays.
        let free = Rect::new(600.0, 300.0, 100.0, 100.0);
        assert_eq!(free_spot(free, bounds, &[other]), Some(free));
    }

    fn sample(screen: u32, x: f32, y: f32, w: f32, h: f32) -> Widget {
        Widget {
            kind: "notes".into(),
            style: "paper".into(),
            screen,
            x,
            y,
            width: w,
            height: h,
            ..Widget::default()
        }
    }

    #[test]
    fn screen_keys_round_trip() {
        let sizes = [(1536.0, 864.0), (1920.0, 1080.0)];
        let key = screens_key(&sizes);
        assert_eq!(key, "1536x864+1920x1080");
        assert_eq!(key_sizes(&key), sizes);
    }

    #[test]
    fn layouts_fit_a_smaller_set_of_screens() {
        // Two big screens → one laptop screen.
        let from = [(2560.0, 1440.0), (1920.0, 1080.0)];
        let to = [(1280.0, 720.0)];
        let widgets = [
            sample(0, 0.1, 0.1, 600.0, 400.0),
            sample(1, 0.1, 0.1, 500.0, 300.0),
            sample(0, 0.9, 0.9, 400.0, 300.0),
        ];
        let fitted = fit_layout(&widgets, &from, &to);
        let bounds = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let rects: Vec<Rect> = fitted.iter().map(|w| rect_of(w, bounds, bounds)).collect();
        for (i, (w, r)) in fitted.iter().zip(&rects).enumerate() {
            // All on the one screen, inside it, smaller than before.
            assert_eq!(w.screen, 0);
            assert!(r.x >= 0.0 && r.y >= 0.0 && r.right() <= 1280.0 && r.bottom() <= 720.0);
            assert!(w.width <= widgets[i].width);
            // Not under the style's least size.
            let (mw, mh) = norbanner_config::widget_min_size("notes", "paper");
            assert!(w.width >= mw && w.height >= mh);
            // None covers another.
            let others: Vec<Rect> = rects
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, r)| *r)
                .collect();
            assert!(!overlaps(*r, &others), "widget {i} covers another");
        }
    }

    #[test]
    fn layouts_keep_their_place_on_the_same_screens() {
        let sizes = [(1920.0, 1080.0)];
        let widgets = [sample(0, 0.2, 0.3, 300.0, 200.0)];
        let fitted = fit_layout(&widgets, &sizes, &sizes);
        assert!((fitted[0].x - 0.2).abs() < 1e-4 && (fitted[0].y - 0.3).abs() < 1e-4);
        assert!((fitted[0].width - 300.0).abs() < 1e-4);
    }

    #[test]
    fn widgets_touching_cells_do_not_block_them() {
        let widget = Rect::new(CELL.0, 0.0, CELL.0, CELL.1);
        let blocked = blocked_cells((0.0, 0.0), 3, 1, &[widget], CELL);
        assert_eq!(blocked, [false, true, false]);
    }

    #[test]
    fn widget_blocking_uses_the_scaled_icon_cells() {
        let cell = icon_cell(32);
        let widget = Rect::new(cell.0, 0.0, cell.0, cell.1);

        let blocked = blocked_cells((0.0, 0.0), 3, 1, &[widget], cell);

        assert_eq!(blocked, [false, true, false]);
    }

    #[test]
    fn scaled_icon_cells_place_items_clear_of_widgets() {
        for size in [16, 32, 46, 64] {
            let cell = icon_cell(size);
            let widget = Rect::new(cell.0, 0.0, cell.0, cell.1);
            let blocked = blocked_cells((0.0, 0.0), 3, 1, &[widget], cell);
            let placed = place_icons(3, 1, &blocked, &[Some((1, 0)), None]);

            assert!(
                placed
                    .iter()
                    .all(|cell| cell.is_some_and(|cell| cell != (1, 0))),
                "icon size {size}"
            );
            assert_ne!(placed[0], placed[1], "icon size {size}");
        }
    }

    #[test]
    fn widgets_stay_on_screen() {
        let bounds = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let widget = Widget {
            x: 0.95,
            y: 0.9,
            width: 300.0,
            height: 200.0,
            ..Widget::default()
        };
        let r = rect_of(&widget, bounds, bounds);
        assert!(r.right() <= 1000.0 && r.bottom() <= 600.0);
        assert_eq!((r.w, r.h), (300.0, 200.0));
    }

    #[test]
    fn widgets_stay_clear_of_the_bar_on_any_edge() {
        let bounds = Rect::new(0.0, 0.0, 1366.0, 768.0);
        // Placed hard against every corner.
        let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let mut config = Config::default();
            config.bar.side = side;
            config.bar.persistent = true;
            let t = crate::tokens::Tokens::for_scale(&config, 1.0);
            let safe = safe_area(&config, &t, bounds);
            let bar =
                crate::modules::bar::width(t.bar_inner, config.border.thickness, t.padding.small);
            for (x, y) in corners {
                let widget = Widget {
                    x,
                    y,
                    width: 200.0,
                    height: 120.0,
                    ..Widget::default()
                };
                let r = rect_of(&widget, bounds, safe);
                match side {
                    Side::Left => assert!(r.x >= bar),
                    Side::Right => assert!(r.right() <= bounds.w - bar),
                    Side::Top => assert!(r.y >= bar),
                    Side::Bottom => assert!(r.bottom() <= bounds.h - bar),
                }
                assert!(r.x >= safe.x && r.right() <= safe.right());
                assert!(r.y >= safe.y && r.bottom() <= safe.bottom());
            }
        }
    }

    #[test]
    fn widgets_use_the_bar_edge_on_a_screen_without_bar() {
        let bounds = Rect::new(0.0, 0.0, 1366.0, 768.0);
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let mut config = Config::default();
            config.bar.side = side;
            config.bar.persistent = true;
            let t = crate::tokens::Tokens::for_scale(&config, 1.0);
            let with = safe_area_with_bar(&config, &t, bounds, true);
            let without = safe_area_with_bar(&config, &t, bounds, false);
            let gap = t.padding.small;
            let border = config.border.thickness;
            // Without a bar only the border and the breathing room remain.
            assert!((without.x - (border + gap)).abs() < 0.001);
            assert!((without.y - (border + gap)).abs() < 0.001);
            assert!((without.right() - (bounds.w - border - gap)).abs() < 0.001);
            assert!((without.bottom() - (bounds.h - border - gap)).abs() < 0.001);
            // With the bar on this edge, its edge is inset by the bar's width.
            match side {
                Side::Left => assert!(with.x > without.x),
                Side::Right => assert!(with.right() < without.right()),
                Side::Top => assert!(with.y > without.y),
                Side::Bottom => assert!(with.bottom() < without.bottom()),
            }
        }
    }
}
