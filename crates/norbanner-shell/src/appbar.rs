//! Registering the dock as an *AppBar* reserves a strip along a screen edge
//! (bottom, left or right for the dock, top for the menu bar) so maximized
//! windows end beside it, and notifies when an app enters or exits
//! full-screen mode.

use std::{
    mem::size_of,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::{HWND, RECT},
    System::Threading::GetCurrentProcessId,
    UI::{
        Shell::{
            ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE,
            ABM_SETPOS, APPBARDATA, SHAppBarMessage,
        },
        WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow},
    },
};

pub const ABN_FULLSCREENAPP: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// The strip `thickness` pixels deep along `edge` of `screen`.
fn strip(edge: Edge, screen: RECT, thickness: i32) -> RECT {
    match edge {
        Edge::Top => RECT {
            bottom: screen.top + thickness,
            ..screen
        },
        Edge::Bottom => RECT {
            top: screen.bottom - thickness,
            ..screen
        },
        Edge::Left => RECT {
            right: screen.left + thickness,
            ..screen
        },
        Edge::Right => RECT {
            left: screen.right - thickness,
            ..screen
        },
    }
}

/// `rect` given back its depth from the edge: another bar on the same edge
/// (the Windows taskbar before it hides) pushes it inward.
fn keep_thickness(edge: Edge, mut rect: RECT, thickness: i32) -> RECT {
    match edge {
        Edge::Top => rect.bottom = rect.top + thickness,
        Edge::Bottom => rect.top = rect.bottom - thickness,
        Edge::Left => rect.right = rect.left + thickness,
        Edge::Right => rect.left = rect.right - thickness,
    }
    rect
}

/// The system granted the strip: right edge, right depth. Along the edge it
/// may be shorter (a side bar ends at the menu bar on top), which is fine;
/// demanding the full length would retry, and notify, forever.
fn granted(edge: Edge, got: RECT, wanted: RECT) -> bool {
    match edge {
        Edge::Top | Edge::Bottom => got.top == wanted.top && got.bottom == wanted.bottom,
        Edge::Left | Edge::Right => got.left == wanted.left && got.right == wanted.right,
    }
}

fn edge_code(edge: Edge) -> u32 {
    match edge {
        Edge::Top => ABE_TOP,
        Edge::Bottom => ABE_BOTTOM,
        Edge::Left => ABE_LEFT,
        Edge::Right => ABE_RIGHT,
    }
}

/// How long a removed AppBar still blocks its edge: a dock that removes and
/// re-registers its bar back to back (MyDockFinder) must not let our strip
/// slip to the edge in the gap.
const REMOVED_GRACE: Duration = Duration::from_secs(2);

/// Another process's AppBar, as seen in the messages the tray host forwards.
#[derive(Clone, Copy, Debug)]
struct OtherBar {
    hwnd: usize,
    pid: u32,
    edge: u32,
    rect: RECT,
    /// When the app removed the bar, or `None` while it is registered.
    removed: Option<Instant>,
}

impl OtherBar {
    /// Whether this bar still holds `edge` over `screen` at `now`, given
    /// whether its window is still alive. A valid strip already makes
    /// `ABM_QUERYPOS` push ours inward; only a degenerate or off-monitor one
    /// (what MyDockFinder writes when it re-registers above a stacked strip)
    /// has to be remembered here.
    fn holds(&self, edge: Edge, screen: RECT, alive: bool, now: Instant) -> bool {
        if !alive || self.edge != edge_code(edge) {
            return false;
        }
        if self
            .removed
            .is_some_and(|at| now.saturating_duration_since(at) >= REMOVED_GRACE)
        {
            return false;
        }
        let usable = self.rect.right > self.rect.left && self.rect.bottom > self.rect.top;
        !usable
            && match edge {
                Edge::Top | Edge::Bottom => {
                    self.rect.left < screen.right && self.rect.right > screen.left
                }
                Edge::Left | Edge::Right => {
                    self.rect.top < screen.bottom && self.rect.bottom > screen.top
                }
            }
    }
}

fn others() -> &'static Mutex<Vec<OtherBar>> {
    static OTHERS: OnceLock<Mutex<Vec<OtherBar>>> = OnceLock::new();
    OTHERS.get_or_init(|| Mutex::new(Vec::new()))
}

fn window_pid(hwnd: usize) -> u32 {
    let mut pid = 0u32;
    // SAFETY: Read-only query on the window handle the shell reported.
    unsafe {
        GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&raw mut pid));
    }
    pid
}

/// Notes an `SHAppBarMessage` from another process that the tray host is about
/// to forward to Explorer. Some docks (MyDockFinder) re-register their AppBar
/// with a degenerate rectangle while Norbanner's strip is stacked above theirs;
/// Explorer then stops reporting them as blocking, but their window is still
/// holding the edge. [`other_on_edge`] remembers the window until it is gone.
pub fn note_message(message: u32, hwnd: usize, edge: u32, rect: RECT) {
    if hwnd == 0 {
        return;
    }
    let pid = window_pid(hwnd);
    // SAFETY: Read-only process id of this process.
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return;
    }
    let now = Instant::now();
    let Ok(mut bars) = others().lock() else {
        return;
    };
    match message {
        // A new registration says nothing about the strip yet; `ABM_SETPOS`
        // does. It only cancels a pending removal of a bar we already know.
        ABM_NEW => {
            if let Some(bar) = bars.iter_mut().find(|b| b.hwnd == hwnd) {
                bar.pid = pid;
                bar.removed = None;
            }
        }
        ABM_SETPOS => {
            if let Some(bar) = bars.iter_mut().find(|b| b.hwnd == hwnd) {
                bar.pid = pid;
                bar.edge = edge;
                bar.rect = rect;
                bar.removed = None;
            } else {
                bars.push(OtherBar {
                    hwnd,
                    pid,
                    edge,
                    rect,
                    removed: None,
                });
            }
        }
        ABM_REMOVE => {
            if let Some(bar) = bars.iter_mut().find(|b| b.hwnd == hwnd) {
                bar.removed = Some(now);
            }
        }
        _ => {}
    }
}

/// Whether another process's AppBar window is still alive on `edge` over
/// `screen` while its strip cannot block `ABM_QUERYPOS` (a degenerate or
/// off-monitor rectangle). Entries whose window or process is gone, or whose
/// removal outlived the grace period, are forgotten.
pub fn other_on_edge(edge: Edge, screen: RECT) -> bool {
    let now = Instant::now();
    let Ok(mut bars) = others().lock() else {
        return false;
    };
    bars.retain(|b| {
        // SAFETY: Read-only queries; destroyed windows return false.
        let alive = unsafe {
            IsWindow(Some(HWND(b.hwnd as *mut _))).as_bool() && window_pid(b.hwnd) == b.pid
        };
        alive
            && !b
                .removed
                .is_some_and(|at| now.saturating_duration_since(at) >= REMOVED_GRACE)
    });
    bars.iter().any(|b| b.holds(edge, screen, true, now))
}

/// The system accepted the strip: it kept the depth we asked for and lies
/// inside the monitor. Along the edge it may be shorter (a side bar ends at
/// a bar on top), and another AppBar on the same edge (the Windows taskbar,
/// another dock) may have pushed it inward: Windows then stacks it above
/// that bar instead of overlapping it, which still reserves its depth.
fn placed(edge: Edge, got: RECT, screen: RECT, thickness: i32) -> bool {
    match edge {
        Edge::Top | Edge::Bottom => {
            got.bottom - got.top == thickness
                && got.top >= screen.top
                && got.bottom <= screen.bottom
                && got.right > got.left
                && got.left >= screen.left
                && got.right <= screen.right
        }
        Edge::Left | Edge::Right => {
            got.right - got.left == thickness
                && got.left >= screen.left
                && got.right <= screen.right
                && got.bottom > got.top
                && got.top >= screen.top
                && got.bottom <= screen.bottom
        }
    }
}

pub struct AppBar {
    hwnd: HWND,
    callback: u32,
    /// Whether the hidden window is currently registered with Explorer.
    registered: bool,
    /// The rectangle the system last accepted for this bar, wherever it
    /// stacked it.
    placed: Option<RECT>,
    /// Another AppBar holds this edge: on the bar's edge it pushed our strip
    /// inward (stacked); on a frame edge we stepped aside for it (yielded).
    /// The edge is reserved by that bar, so it must not be overwritten with
    /// SPI_SETWORKAREA.
    covered: bool,
}

impl AppBar {
    /// Registers `hwnd` as an AppBar. Notifications are sent to that window
    /// using `callback`, with the notification code in `wParam`.
    #[must_use]
    pub fn register(hwnd: HWND, callback: u32) -> Option<Self> {
        let mut appbar = Self {
            hwnd,
            callback,
            registered: false,
            placed: None,
            covered: false,
        };
        appbar.ensure_registered().then_some(appbar)
    }

    /// Registers the hidden window with Explorer if it is not registered
    /// (after a strip was withdrawn to yield its edge).
    fn ensure_registered(&mut self) -> bool {
        if self.registered {
            return true;
        }
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uCallbackMessage: self.callback,
            ..Default::default()
        };
        // SAFETY: `data` is a valid APPBARDATA with its size initialized.
        let ok = unsafe { SHAppBarMessage(ABM_NEW, &mut data) } != 0;
        self.registered = ok;
        ok
    }

    /// Takes our strip off the edge (unregisters the hidden AppBar) and
    /// remembers the edge as held by another bar.
    fn withdraw(&mut self) {
        if self.registered {
            let mut data = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: self.hwnd,
                ..Default::default()
            };
            // SAFETY: `data` is a valid APPBARDATA with its size initialized.
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
            self.registered = false;
        }
        self.placed = None;
        self.covered = true;
    }

    /// Reserves a strip `thickness` pixels deep along `edge` of monitor
    /// `screen`.
    ///
    /// `stack` is true for the edge the bar itself sits on: if another AppBar
    /// already holds it (a dock, the taskbar before it hides), Windows stacks
    /// our strip above it, and that placement is accepted; [`Self::stacked`]
    /// and [`Self::outer_free`] let it return to the edge once the other bar
    /// is gone. On the frame's other edges (`stack` false) the tiny border
    /// strip yields to the other bar instead: stacking it above a dock left
    /// the dock's whole height free again when the dock re-registered. Once
    /// the other bar lets go, the work area grows and the work-area check
    /// reserves the frame edge again.
    ///
    /// Returns whether the edge is covered: ours at the outer edge, stacked
    /// on the bar's edge, or held by the other AppBar we yielded to. Only a
    /// real failure asking for the direct work-area fallback returns false.
    pub fn reserve(&mut self, edge: Edge, screen: RECT, thickness: i32, stack: bool) -> bool {
        let wanted = strip(edge, screen, thickness);
        // Already at the outer edge with the right depth; along the edge it
        // may be shorter because of a perpendicular bar, which is fine.
        if self.registered
            && self.placed.is_some_and(|got| {
                placed(edge, got, screen, thickness) && granted(edge, got, wanted)
            })
        {
            return true;
        }
        // On the bar's edge, keep a stacked strip where it is while another
        // AppBar's window still holds the edge: Explorer may not be reporting
        // its strip right now (a dock that re-registered with a degenerate
        // rectangle), and asking again would slip ours to the outer edge and
        // uncover it.
        if stack && (self.placed.is_some() || self.covered) && other_on_edge(edge, screen) {
            return true;
        }
        if !self.ensure_registered() {
            // Nothing can be placed without a registration; an edge yielded
            // earlier stays covered, anything else needs the fallback.
            return self.covered && self.placed.is_none();
        }

        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uEdge: edge_code(edge),
            rc: wanted,
            ..Default::default()
        };
        // SAFETY: `data` has its size initialized and remains valid for both
        // synchronous calls. Another bar on the same edge pushes the strip
        // inward, so its thickness is preserved there.
        unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
        data.rc = keep_thickness(edge, data.rc, thickness);
        let pushed = !granted(edge, data.rc, wanted);
        if pushed && !stack {
            // The frame strip steps aside for the bar holding the edge.
            self.withdraw();
            return true;
        }
        // SAFETY: same valid APPBARDATA.
        let set = unsafe { SHAppBarMessage(ABM_SETPOS, &mut data) } != 0;
        let got = data.rc;
        if set && placed(edge, got, screen, thickness) {
            // A stacked strip on the bar's edge is a granted reservation, not
            // a failure: falling back to SPI_SETWORKAREA here overwrote the
            // work area of the bar that pushed it (MyDockFinder), which then
            // re-registered its AppBar above ours and left a whole dock's
            // height unused.
            self.placed = Some(got);
            self.covered = false;
            return true;
        }
        if pushed {
            // Another bar takes the whole edge (our strip got no room on the
            // monitor): the edge is reserved by that bar, so do not overwrite
            // its work area; withdraw and try again when it lets go.
            self.withdraw();
            return true;
        }
        // SETPOS failed or gave nothing usable without being pushed: keep any
        // reservation we had, and only report failure (for the direct
        // work-area fallback) when we have none to stand on.
        self.placed.is_some() || (self.registered && self.covered)
    }

    /// Whether another AppBar pushed the strip away from the outer edge or
    /// takes the whole edge, so it should be put back once that bar lets go.
    pub fn stacked(&self, edge: Edge, screen: RECT, thickness: i32) -> bool {
        let wanted = strip(edge, screen, thickness);
        self.covered
            || self.placed.is_some_and(|got| {
                !granted(edge, got, wanted) && placed(edge, got, screen, thickness)
            })
    }

    /// Whether the strip can return to the outer edge of `screen` now, asked
    /// without moving anything (no position change, no notification).
    pub fn outer_free(&self, edge: Edge, screen: RECT, thickness: i32) -> bool {
        let wanted = strip(edge, screen, thickness);
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uEdge: edge_code(edge),
            rc: wanted,
            ..Default::default()
        };
        // SAFETY: `data` is a valid APPBARDATA; ABM_QUERYPOS only writes its `rc`.
        let got = unsafe {
            SHAppBarMessage(ABM_QUERYPOS, &mut data);
            keep_thickness(edge, data.rc, thickness)
        };
        granted(edge, got, wanted) && placed(edge, got, screen, thickness)
    }
}

impl Drop for AppBar {
    fn drop(&mut self) {
        if !self.registered {
            return;
        }
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            ..Default::default()
        };
        // SAFETY: `data` has its size initialized and remains valid for the synchronous call.
        unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    #[test]
    fn each_edge_reserves_its_own_strip() {
        assert_eq!(strip(Edge::Bottom, SCREEN, 90).top, 990);
        assert_eq!(strip(Edge::Top, SCREEN, 35).bottom, 35);
        let left = strip(Edge::Left, SCREEN, 90);
        assert_eq!(
            (left.left, left.right, left.top, left.bottom),
            (0, 90, 0, 1080)
        );
        let right = strip(Edge::Right, SCREEN, 90);
        assert_eq!((right.left, right.right), (1830, 1920));
    }

    #[test]
    fn a_side_strip_shortened_by_the_menu_bar_still_counts_as_granted() {
        let wanted = strip(Edge::Left, SCREEN, 90);
        let below_bar = RECT { top: 35, ..wanted };
        assert!(granted(Edge::Left, below_bar, wanted));
        let pushed = RECT {
            left: 48,
            right: 138,
            ..wanted
        };
        assert!(!granted(Edge::Left, pushed, wanted));
        assert_eq!(keep_thickness(Edge::Left, pushed, 90).right, 138);
        assert_eq!(keep_thickness(Edge::Right, wanted, 60).left, 30);
    }

    #[test]
    fn a_strip_stacked_above_another_bar_still_counts_as_placed() {
        let wanted = strip(Edge::Bottom, SCREEN, 2);
        assert!(placed(Edge::Bottom, wanted, SCREEN, 2));
        // Another dock takes the bottom edge; our strip is stacked above it.
        let pushed = RECT {
            bottom: 1000,
            ..wanted
        };
        let stacked = keep_thickness(Edge::Bottom, pushed, 2);
        assert_eq!((stacked.top, stacked.bottom), (998, 1000));
        assert!(placed(Edge::Bottom, stacked, SCREEN, 2));
        assert!(!granted(Edge::Bottom, stacked, wanted));
        // A strip pushed clean out of the monitor grants nothing.
        let outside = RECT {
            top: -8,
            bottom: -6,
            ..wanted
        };
        assert!(!placed(Edge::Bottom, outside, SCREEN, 2));
    }

    #[test]
    fn a_degenerate_strip_from_another_bar_holds_the_edge_only_while_alive() {
        let now = Instant::now();
        let bar = OtherBar {
            hwnd: 0x1234,
            pid: 42,
            edge: ABE_BOTTOM,
            rect: RECT {
                left: 2,
                top: 1080,
                right: 1918,
                bottom: 1076,
            },
            removed: None,
        };
        assert!(bar.holds(Edge::Bottom, SCREEN, true, now));
        assert!(!bar.holds(Edge::Bottom, SCREEN, false, now));
        assert!(!bar.holds(Edge::Top, SCREEN, true, now));
        // A valid strip already blocks through ABM_QUERYPOS itself.
        let valid = OtherBar {
            rect: strip(Edge::Bottom, SCREEN, 85),
            ..bar
        };
        assert!(!valid.holds(Edge::Bottom, SCREEN, true, now));
        // A removed bar holds only during the grace period.
        let removed = OtherBar {
            removed: Some(now),
            ..bar
        };
        assert!(removed.holds(Edge::Bottom, SCREEN, true, now + Duration::from_secs(1)));
        assert!(!removed.holds(Edge::Bottom, SCREEN, true, now + REMOVED_GRACE));
        // Another monitor's bar is not on this edge.
        let other_monitor = OtherBar {
            rect: RECT {
                left: 1920,
                top: 1080,
                right: 3840,
                bottom: 1076,
            },
            ..bar
        };
        assert!(!other_monitor.holds(Edge::Bottom, SCREEN, true, now));
    }
}
