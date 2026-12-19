//! Confirmation before shutting down or restarting, in Norbanner's own UI:
//! a scrim over every screen and a centred card with Cancel and the action.

use std::time::Instant;

use norbanner_core::geom::Rect;
use norbanner_shell::session::Action as SessionAction;

use crate::{actions::Action, icons, render::paint::TextStyle, strings::word, ui::Ui};

/// Whether `action` asks for confirmation when `session.confirm_power` is on:
/// shutting down and restarting do; lock, sign out, sleep and hibernate do not.
pub fn needs_confirmation(action: SessionAction) -> bool {
    matches!(action, SessionAction::Shutdown | SessionAction::Reboot)
}

/// A shut down or restart waiting for the user's answer, and when it was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub action: SessionAction,
    pub at: Instant,
}

impl Confirm {
    pub fn new(action: SessionAction) -> Self {
        Self {
            action,
            at: Instant::now(),
        }
    }

    pub fn title(self) -> &'static str {
        word(match self.action {
            SessionAction::Reboot => "power_confirm_restart_title",
            _ => "power_confirm_shutdown_title",
        })
    }

    pub fn body(self) -> &'static str {
        word(match self.action {
            SessionAction::Reboot => "power_confirm_restart_body",
            _ => "power_confirm_shutdown_body",
        })
    }

    pub fn confirm_label(self) -> &'static str {
        word(match self.action {
            SessionAction::Reboot => "session_restart",
            _ => "session_shutdown",
        })
    }
}

/// Draws the confirmation over `r` (the whole screen) and registers its hits.
///
/// Every screen is darkened, but the card with its buttons only on the main
/// screen (`primary`): the other monitors are just dimmed by the scrim.
/// Hits are added last, so they win over the UI behind: the scrim cancels,
/// the card swallows clicks, and the two buttons sit on top of both.
pub fn draw(ui: &mut Ui, r: Rect, confirm: Confirm, now: Instant, primary: bool) {
    let pal = *ui.pal;
    let t = *ui.t;
    let appear = (now.saturating_duration_since(confirm.at).as_secs_f32() / 0.16).clamp(0.0, 1.0);
    let fade = 1.0 - (1.0 - appear).powi(3);
    if !primary {
        let base = ui.p.opacity;
        ui.p.opacity = base * fade;
        ui.click(r, Action::CancelPower);
        ui.p.rect(r, 0.0, pal.scrim.with_alpha(0.58));
        ui.p.opacity = base;
        return;
    }
    let room_w = (r.w - 24.0).max(240.0);
    let width = (t.font.normal * 26.0).min(room_w);
    let pad = t.padding.extra_large.min(width * 0.14).max(14.0);
    let inner = (width - pad * 2.0).max(120.0);
    let gap = t.spacing.medium;
    let button_h = (t.font.normal * 2.6).max(38.0);
    let icon_side = t.icon.large * 2.4;
    let title_style = TextStyle::new(t.font.large).weight(700.0).center();
    let body_style = TextStyle::new(t.font.normal).wrap().center();
    let (_, title_h) = ui.p.measure(confirm.title(), title_style);
    let title_h = title_h.max(t.font.large * 1.3);
    let (body_w, _) = ui.p.measure(confirm.body(), body_style);
    let lines = (body_w * 1.06 / inner).ceil().clamp(1.0, 3.0);
    let body_h = lines * t.font.normal * 1.45 + t.font.small * 0.5;
    let height =
        (pad * 2.0 + icon_side + gap + title_h + gap * 0.5 + body_h + gap * 1.5 + button_h)
            .min((r.h - 24.0).max(200.0));
    let card = Rect::new(
        r.x + (r.w - width) / 2.0,
        r.y + (r.h - height) / 2.0,
        width,
        height,
    );
    let radius = t.rounding.extra_large.min(height / 2.0);

    // Clicking the scrim cancels; the card swallows clicks that miss its
    // buttons (later hits come first in `Screen::hit_at`).
    ui.click(r, Action::CancelPower);
    ui.click(card, Action::IgnoreClick);

    let base = ui.p.opacity;
    ui.p.opacity = base * fade;

    // The scrim dims the screen; the card sits over it.
    ui.p.rect(r, 0.0, pal.scrim.with_alpha(0.58));
    if !ui.p.lens(card, radius) {
        ui.p.glow(card, radius, pal.shadow.with_alpha(0.5), 18.0);
        ui.p.rect(card, radius, pal.surface_container_high.fade(0.98));
    }
    let edge = if ui.p.glass.is_some() { 0.7 } else { 0.5 };
    ui.p.outline(
        card.inset(0.5),
        radius,
        1.0,
        pal.outline_variant.with_alpha(edge),
    );

    let (accent, on_accent, glyph) = match confirm.action {
        SessionAction::Reboot => (pal.primary, pal.on_primary, icons::RESTART_ALT),
        _ => (pal.error, pal.on_error, icons::POWER_SETTINGS_NEW),
    };
    let cx = card.x + card.w / 2.0;
    let top = card.y + pad;
    let disc_cy = top + icon_side / 2.0;
    let disc = Rect::new(
        cx - icon_side / 2.0,
        disc_cy - icon_side / 2.0,
        icon_side,
        icon_side,
    );
    ui.p.circle(cx, disc_cy, icon_side / 2.0, accent.with_alpha(0.16));
    ui.p.outline(disc, icon_side / 2.0, 1.0, accent.with_alpha(0.4));
    ui.p.icon(glyph, cx, disc_cy, icon_side * 0.52, 1.0, accent);

    let title_y = top + icon_side + gap;
    ui.p.text(
        confirm.title(),
        Rect::new(card.x + pad, title_y, inner, title_h),
        title_style,
        pal.on_surface,
    );
    let body_y = title_y + title_h + gap * 0.5;
    ui.p.text(
        confirm.body(),
        Rect::new(card.x + pad, body_y, inner, body_h),
        body_style,
        pal.on_surface_variant,
    );

    let buttons_y = card.bottom() - pad - button_h;
    let button_w = ((inner - gap) / 2.0).max(1.0);
    let cancel = Rect::new(card.x + pad, buttons_y, button_w, button_h);
    let confirm_rect = Rect::new(cancel.right() + gap, buttons_y, button_w, button_h);
    let button_radius = button_h / 2.0;

    ui.p.rect(cancel, button_radius, pal.surface_container_highest);
    ui.button(cancel, button_radius, pal.on_surface, Action::CancelPower);
    ui.p.text(
        word("power_confirm_cancel"),
        cancel,
        TextStyle::new(t.font.normal).weight(650.0).center(),
        pal.on_surface,
    );

    ui.p.rect(confirm_rect, button_radius, accent);
    ui.button(confirm_rect, button_radius, on_accent, Action::ConfirmPower);
    ui.p.text(
        confirm.confirm_label(),
        confirm_rect,
        TextStyle::new(t.font.normal).weight(700.0).center(),
        on_accent,
    );
    ui.p.opacity = base;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_power_off_and_restart_ask_first() {
        assert!(needs_confirmation(SessionAction::Shutdown));
        assert!(needs_confirmation(SessionAction::Reboot));
        for action in [
            SessionAction::Lock,
            SessionAction::Logout,
            SessionAction::Sleep,
            SessionAction::Hibernate,
        ] {
            assert!(!needs_confirmation(action));
        }
    }

    #[test]
    fn a_confirmation_keeps_the_action_and_its_words() {
        let shutdown = Confirm::new(SessionAction::Shutdown);
        let restart = Confirm::new(SessionAction::Reboot);
        assert_eq!(shutdown.action, SessionAction::Shutdown);
        assert_eq!(restart.action, SessionAction::Reboot);
        assert!(!shutdown.title().is_empty());
        assert!(!shutdown.body().is_empty());
        assert!(!shutdown.confirm_label().is_empty());
        assert_ne!(shutdown.title(), restart.title());
        assert_ne!(shutdown.confirm_label(), restart.confirm_label());
    }
}
