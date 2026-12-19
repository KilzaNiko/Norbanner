//! Exclusive zones, as Hyprland gives layer surfaces: each monitor's work
//! area is shrunk by the bar (on its side) and the frame (the other edges).
//! Maximized windows, desktop icons and Windows' own panels then stay
//! inside the frame.
//!
//! Two things hold it together:
//! - four invisible windows per monitor registered as AppBars, one on each
//!   edge, as deep as the bar or the frame. Explorer recomputes the work
//!   area by itself now and then (the hour changing, settings, waking), and
//!   with the AppBars registered it lands on the reserved area instead of
//!   the whole screen, so maximized windows never go under the bar. On an
//!   edge another AppBar already holds (a dock, the taskbar), the bar's own
//!   strip stacks above it, as Windows intends, while the frame's other
//!   strips yield to it (stacking a 2 px border above a dock made the dock
//!   reserve its whole height again when it re-registered, leaving a dead
//!   strip above it). A yielded strip is reserved again by the work-area
//!   check once the other bar lets go, and the bar's stacked strip is put
//!   back on the outer edge by `Exclusive::reseat`;
//! - the work area also set directly with `SPI_SETWORKAREA`, computed from
//!   the monitor's rectangle, only as a fallback when the AppBars cannot
//!   reserve an edge. Setting it directly right after a successful AppBar
//!   reservation leaves Explorer's snap target out of step: `Win+Left` and
//!   `Win+Right` then stop working while `Win+Up` and `Win+Down` still do.
//!
//! The original work area is saved before the first change (see
//! `norbanner_shell::workarea`), so it is put back on exit, or by the
//! watchdog after a crash; Explorer drops the AppBars by itself when their
//! windows go away.

use std::sync::atomic::{AtomicU32, Ordering};

use norbanner_shell::{
    appbar::{self, AppBar, Edge},
    workarea::{self, Reserve},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WM_APP, WNDCLASSW,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        },
    },
    core::{PCWSTR, w},
};

const CLASS: PCWSTR = w!("NorbannerShellEdge");
/// The message Explorer sends the AppBars (position changes, full screen);
/// nothing to do with it, the work area is checked on its own.
const WM_APPBAR: u32 = WM_APP + 30;

static REGISTERED: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn edge_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_APPBAR {
        return LRESULT(0);
    }
    // SAFETY: Default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn register_class() {
    if REGISTERED.swap(1, Ordering::Relaxed) == 1 {
        return;
    }
    // SAFETY: Registers a class with a static name and procedure.
    unsafe {
        if let Ok(instance) = GetModuleHandleW(None) {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(edge_proc),
                hInstance: instance.into(),
                lpszClassName: CLASS,
                ..Default::default()
            });
        }
    }
}

/// One edge's hidden AppBar window.
struct Bar {
    edge: Edge,
    hwnd: HWND,
    appbar: Option<AppBar>,
}

impl Drop for Bar {
    fn drop(&mut self) {
        // Unregister before the window goes.
        self.appbar = None;
        // SAFETY: Destroys our own hidden window.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// One monitor's reservation.
#[derive(Default)]
pub struct Exclusive {
    bars: Vec<Bar>,
    /// Monitor, strips reserved and (if the bar is shown here) the edge it
    /// sits on, which is the one that stacks above another bar.
    current: Option<(RECT, Reserve, Option<Edge>)>,
}

impl Exclusive {
    /// Reserves `reserve` (physical pixels) on the edges of `monitor`, or
    /// gives the monitor its own work area back with `None`. `bar_edge` is
    /// the edge the bar itself sits on when this monitor shows it: that strip
    /// stacks above another bar sharing the edge, while the frame's other
    /// strips yield to it. `force` sets everything again even when unchanged
    /// (after Windows reset it).
    pub fn set(
        &mut self,
        monitor: RECT,
        reserve: Option<Reserve>,
        bar_edge: Option<Edge>,
        force: bool,
    ) {
        let Some(reserve) = reserve else {
            self.bars.clear();
            if let Some((monitor, _, _)) = self.current.take() {
                workarea::release(monitor);
            }
            return;
        };
        if !force && self.current == Some((monitor, reserve, bar_edge)) {
            return;
        }
        // The monitor moved or changed size: the old rectangle's saved work
        // area no longer applies.
        if let Some((old, _, _)) = self.current
            && old != monitor
        {
            workarea::release(old);
        }
        let by_appbars = self.reserve_edges(monitor, reserve, force, bar_edge);
        // Explorer computes Windows' snap target from the AppBar strips.
        // Setting the work area directly right after moving them leaves that
        // snap target out of step: Win+Left and Win+Right then do nothing
        // while Win+Up and Win+Down still work. The direct reservation is
        // only the fallback for when an AppBar could not reserve its edge.
        if !by_appbars {
            norbanner_shell::log::line(
                "an edge could not be reserved as an AppBar; setting the work area directly",
            );
            workarea::reserve(monitor, reserve);
        }
        self.current = Some((monitor, reserve, bar_edge));
    }

    /// Puts the bar's own strip back on the outer edge of the monitor once
    /// the AppBar it was stacked above has let go (its window is gone, or its
    /// dock moved to another edge). Frame strips do not need this: they yield
    /// to the other bar and the work-area check takes them up again. Returns
    /// whether the strip moved. Asks the system first without moving
    /// anything, so a strip that is still stacked stays untouched and no
    /// notifications are sent.
    pub fn reseat(&mut self) -> bool {
        // Without the tray host ahead of Explorer, other programs' AppBar
        // messages do not pass through us and `other_on_edge` would be blind;
        // leaving a stacked strip where it is beats uncovering another dock.
        if !crate::tray_host::tracking_reliable() {
            return false;
        }
        let Some((monitor, reserve, Some(bar_edge))) = self.current else {
            return false;
        };
        let mut moved = false;
        for bar in &mut self.bars {
            if bar.edge != bar_edge {
                continue;
            }
            let depth = edge_depth(bar.edge, reserve).max(1);
            let Some(appbar) = bar.appbar.as_mut() else {
                continue;
            };
            if appbar.stacked(bar.edge, monitor, depth)
                && !appbar::other_on_edge(bar.edge, monitor)
                && appbar.outer_free(bar.edge, monitor, depth)
            {
                moved |= appbar.reserve(bar.edge, monitor, depth, true);
            }
        }
        moved
    }

    /// Registers (or moves) the four edge AppBars, so Explorer's own
    /// recomputing of the work area keeps the reservation. Returns whether
    /// every edge is covered: granted to us (at the outer edge, or stacked on
    /// the bar's edge) or held by another AppBar the frame strip yielded to.
    fn reserve_edges(
        &mut self,
        monitor: RECT,
        reserve: Reserve,
        force: bool,
        bar_edge: Option<Edge>,
    ) -> bool {
        if self.bars.is_empty() {
            register_class();
            for edge in [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom] {
                // SAFETY: A hidden, never-shown popup owned by this thread.
                let hwnd = unsafe {
                    CreateWindowExW(
                        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                        CLASS,
                        w!("Norbanner edge"),
                        WS_POPUP,
                        0,
                        0,
                        0,
                        0,
                        None,
                        None,
                        GetModuleHandleW(None).ok().map(Into::into),
                        None,
                    )
                };
                let Ok(hwnd) = hwnd else { continue };
                let appbar = AppBar::register(hwnd, WM_APPBAR);
                self.bars.push(Bar { edge, hwnd, appbar });
            }
        }
        let mut reserved = self.bars.len() == 4;
        for bar in &mut self.bars {
            let depth = edge_depth(bar.edge, reserve);
            if force || bar.appbar.is_none() {
                // Explorer may have forgotten the AppBar altogether (it
                // restarted, or reset its list): asking for a position
                // again is then ignored, so it is registered anew.
                bar.appbar = None;
                bar.appbar = AppBar::register(bar.hwnd, WM_APPBAR);
            }
            let stack = Some(bar.edge) == bar_edge;
            reserved &= bar
                .appbar
                .as_mut()
                .is_some_and(|appbar| appbar.reserve(bar.edge, monitor, depth.max(1), stack));
        }
        reserved
    }

    /// Whether Windows still keeps the reservation: the monitor's work area
    /// leaves at least the reserved strips free. Windows can reset it on
    /// its own (waking, a display or DPI change, Explorer restarting,
    /// another program), and then desktop icons and maximized windows go
    /// under the bar.
    pub fn holds(&self) -> bool {
        let Some((monitor, reserve, _)) = self.current else {
            return true;
        };
        // SAFETY: Read-only queries.
        let work = unsafe {
            let handle = MonitorFromRect(&raw const monitor, MONITOR_DEFAULTTONULL);
            if handle.is_invalid() {
                return true;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(handle, &raw mut info).as_bool() || info.rcMonitor != monitor {
                return true;
            }
            info.rcWork
        };
        holds(monitor, reserve, work)
    }
}

/// How deep the reserved strip is on `edge`.
fn edge_depth(edge: Edge, reserve: Reserve) -> i32 {
    match edge {
        Edge::Left => reserve.left,
        Edge::Top => reserve.top,
        Edge::Right => reserve.right,
        Edge::Bottom => reserve.bottom,
    }
}

/// Whether `work` leaves `reserve` free along the edges of `monitor`.
fn holds(monitor: RECT, reserve: Reserve, work: RECT) -> bool {
    work.left >= monitor.left + reserve.left
        && work.top >= monitor.top + reserve.top
        && work.right <= monitor.right - reserve.right
        && work.bottom <= monitor.bottom - reserve.bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reset_work_area_no_longer_holds_the_bar() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1366,
            bottom: 768,
        };
        let reserve = Reserve {
            left: 66,
            top: 11,
            right: 11,
            bottom: 11,
        };
        let kept = RECT {
            left: 66,
            top: 11,
            right: 1355,
            bottom: 757,
        };
        assert!(holds(monitor, reserve, kept));
        // Windows' own taskbar strip on top of it is fine.
        assert!(holds(
            monitor,
            reserve,
            RECT {
                bottom: 709,
                ..kept
            }
        ));
        // The whole screen again: icons and windows go under the bar.
        assert!(!holds(monitor, reserve, monitor));
        assert!(!holds(monitor, reserve, RECT { left: 11, ..kept }));
    }
}
