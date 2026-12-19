//! The shell: one hidden control window that receives system notifications
//! and IPC commands, one [`Screen`] per monitor, the services they draw and
//! everything the user can do.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

#[cfg(debug_assertions)]
use std::net::{SocketAddr, TcpStream};

use anyhow::{Context, Result};
use norbanner_config::{Config, Mode, SchemeSource, Side};
use norbanner_shell::{
    desktops::{self, WindowDesktops},
    icons::IconImage,
    launcher as shell_launcher, monitors as displays, session as shell_session, shell_link,
    status::{AudioWatch, NetworkWatch},
    sysinfo::Sampler,
    system, taskbar,
    tracker::{self, WindowTracker},
    watch::{FileWatch, RegistryWatch},
    workarea::{self, Reserve},
};
use norbanner_theme::{Theme, Variant};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO},
        System::{
            Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx},
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_UNICODETEXT,
            Threading::{AttachThreadInput, GetCurrentThreadId},
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            Input::KeyboardAndMouse::{
                GetKeyState, SetFocus, VK_BACK, VK_CAPITAL, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
                VK_LEFT, VK_NEXT, VK_NUMLOCK, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
            },
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, EVENT_OBJECT_CREATE, EVENT_OBJECT_DESTROY,
                EVENT_OBJECT_HIDE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_SHOW,
                EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART,
                EVENT_SYSTEM_MOVESIZEEND, GetCursorPos, GetForegroundWindow,
                GetWindowThreadProcessId, KillTimer, OBJID_WINDOW, PostQuitMessage, RegisterClassW,
                RegisterWindowMessageW, SW_SHOWNORMAL, SetForegroundWindow, SetTimer,
                WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WM_CLOSE, WM_COPYDATA,
                WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY, WM_QUERYENDSESSION, WM_SETTINGCHANGE,
                WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    },
    core::{HSTRING, PCWSTR, w},
};

use crate::{
    actions::Action,
    bluetooth, events,
    events::Event,
    hotkeys::{self, Hooks},
    media::{self, Control},
    modules::{Edge, bar, launcher::LauncherState, session::SessionState},
    render::{Gpu, paint},
    screen::{self, BarDrop, Drag, Screen},
    state::{ActiveWindow, Clock, DesktopApp, LyricsView, SystemState},
    strings,
    tokens::Tokens,
    ui::{HitKind, Slider},
};

mod desk;
mod desk_icons;
mod wallpaper;

pub const HEALTH_CHECK: u32 = WM_APP + 1;
pub const WM_AUDIO: u32 = WM_APP + 10;
pub const WM_NETWORK: u32 = WM_APP + 11;
pub const WM_BLUETOOTH: u32 = WM_APP + 12;
pub const WM_MEDIA: u32 = WM_APP + 13;
pub const WM_DESKTOPS: u32 = WM_APP + 14;
pub const WM_WORKER: u32 = WM_APP + 15;
pub const WM_LOCK_KEYS: u32 = WM_APP + 17;
/// Enter or Space while Star Play waits: PLAY.
pub const WM_STAR_PLAY: u32 = WM_APP + 41;
/// An arrow key on Star Play: YES ↔ NO.
pub const WM_STAR_TOGGLE: u32 = WM_APP + 42;
pub const WM_CONFIG: u32 = WM_APP + 18;
/// The wallpaper's registry key changed.
pub const WM_WALLPAPER: u32 = WM_APP + 19;
/// Wallpaper Engine's own wallpaper changed.
const WM_ENGINE_WALLPAPER: u32 = WM_APP + 22;
/// A lyrics lookup ended.
pub const WM_LYRICS: u32 = WM_APP + 20;
/// Windows was about to show its volume or brightness indicator (hidden).
const WM_SYSTEM_OSD: u32 = WM_APP + 21;
/// Windows' language switcher came up and was hidden.
const WM_LANGUAGE: u32 = WM_APP + 43;

const TIMER_POLL: usize = 1;
const TIMER_SECOND: usize = 2;
const TIMER_WINDOWS: usize = 3;
const TIMER_OSD: usize = 4;
/// A moment after the wallpaper's key changes, so the new file is in place.
const TIMER_WALLPAPER: usize = 5;
/// When the next line of the lyrics starts.
const TIMER_LYRICS: usize = 6;
/// Moves the lyrics island's wave while a song plays.
const TIMER_WAVE: usize = 7;
/// Moves what animates on the desktop (a turning record, waves, hover
/// effects, drop places), only while something does.
pub(crate) const TIMER_DESK_ANIM: usize = 8;
/// How long nothing must have been open before memory is given back.
const REST_AFTER: Duration = Duration::from_secs(12);
/// A look at the pointer, a moment after a burst of mouse movement.
const TIMER_POINTER: usize = 10;
/// The pointer may have rested long enough on an edge shared with another
/// monitor.
const TIMER_DWELL: usize = 40;
/// The keyboard languages bubble may have to go.
const TIMER_KEYBOARD: usize = 41;
/// A keyboard language was asked for: did the app in front take it?
const TIMER_LANGUAGE: usize = 42;
/// Is the panel of Windows that came to the front its Start menu?
const TIMER_START: usize = 43;
/// The Windows key held for a moment: the bar's apps show their numbers.
const TIMER_NUMBERS: usize = 44;
/// Start reaches the front a little before Windows says it is open.
const START_CHECKS: u8 = 8;
/// How long the launcher holds on to the keyboard after taking Start's
/// place: closing, Start hands it to the app that had it.
const START_GRACE: Duration = Duration::from_millis(600);
/// How long the languages stay after Win+Space, and after the pointer
/// leaves them.
const KEYBOARD_SHOWN: Duration = Duration::from_millis(1600);
const KEYBOARD_LEFT: Duration = Duration::from_millis(500);
/// How long that is: longer than crossing to the other monitor takes.
const EDGE_DWELL: Duration = Duration::from_millis(280);
/// How long the pointer rests at the sliders' edge before they come out.
const OSD_DWELL: Duration = Duration::from_millis(400);
/// How often the pointer is looked at, at most, while the mouse moves.
const POINTER_EVERY: Duration = Duration::from_millis(8);
/// How long the poll keeps running after the mouse last moved (hover
/// delays and drawers settling).
const POINTER_LINGER: Duration = Duration::from_millis(1500);

/// A mouse movement is waiting to be looked at (set by `WM_INPUT`, cleared
/// when handled), so a burst of them makes one event.
static POINTER_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Raw mouse input could not be had: the pointer poll always runs.
static NO_RAW_MOUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Lines show this much early, so their slide is under way as they are
/// sung (the word sweep itself follows the exact position).
const LYRICS_LEAD: Duration = Duration::from_millis(80);

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static CONFIG_CHANGED: AtomicU32 = AtomicU32::new(0);

/// Results from background workers.
enum Work {
    Theme(u64, u32),
    /// Every app, the ids of those pinned to Windows' taskbar, and how
    /// much Windows has seen each used.
    Apps(
        Vec<norbanner_shell::apps::App>,
        Vec<norbanner_shell::pins::Pin>,
        std::collections::HashMap<String, u32>,
    ),
    Avatar(IconImage),
    Logo(IconImage),
    Backdrop(u64, IconImage),
    /// The colours beside the corners of the windows' hole, per monitor.
    Corners(Vec<(isize, [[f32; 4]; 4])>),
    /// Pictures of windows for the windows panel.
    Previews(Vec<(isize, Option<IconImage>)>),
    /// The apps running in the background, for the tray bubble.
    Tray(Vec<norbanner_shell::tray_apps::TrayApp>),
    /// The apps with sound, for the volume mixer.
    Mixer(Vec<norbanner_shell::mixer::AppVolume>),
    /// The speakers and the microphones, for the volume mixer.
    AudioDevices(
        Vec<norbanner_shell::audio_devices::Device>,
        Vec<norbanner_shell::audio_devices::Device>,
    ),
    /// A Wi-Fi scan.
    Wifi(norbanner_shell::wifi::Report),
    /// How joining a network went.
    WifiJoined(String, norbanner_shell::wifi::Outcome),
    /// A Bluetooth look; `true` when it included a search nearby.
    Bluetooth(norbanner_shell::bluetooth::Report, bool),
    /// How a change to a device went: its id, whether it worked, and the
    /// words' key for when it did not.
    BluetoothDone(String, bool, &'static str),
    Brightness(isize, f32),
    Weather(Result<crate::weather::Report, String>),
    /// The bar's pins, rebuilt after `bar.pins` changed.
    Pins(Vec<norbanner_shell::pins::Pin>),
    /// An app to add to the bar's pins (asked for from its menu).
    Pinned(norbanner_shell::pins::Pin),
    /// The wallpaper at the screens' size, for the desktop.
    Wallpaper(u64, norbanner_shell::icons::IconImage),
    /// The subject of the wallpaper with that number, if it has one.
    Subject(u32, Option<norbanner_shell::subject::Subject>),
    /// Claude Code's tokens, for the Claude widget.
    Claude(norbanner_shell::claude_usage::Usage),
    /// A picture of a file on the dashboard's shelf.
    ShelfThumb(PathBuf, Option<IconImage>),
    /// A wallpaper's picture for the launcher's gallery.
    WallThumb(PathBuf, Option<IconImage>),
    /// A wallpaper was set (or not).
    WallpaperSet(PathBuf, bool),
    /// What the Desktop folder holds, and (the first time) where Windows'
    /// desktop showed it.
    DeskItems(
        Vec<norbanner_shell::desktop_items::DesktopItem>,
        Vec<(String, i32, i32)>,
    ),
}

/// What the volume mixer's worker does, off the UI thread.
enum MixerJob {
    /// Look again at the apps playing and the sound devices.
    Refresh,
    /// Set an app's level (above zero also unmutes it).
    SetLevel(String, f32),
    /// Mute or unmute an app.
    SetMute(String, bool),
}

unsafe extern "system" fn control_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            // SAFETY: This is a WM_COPYDATA being handled.
            let Some(command) = (unsafe { shell_link::read_command(lparam) }) else {
                return LRESULT(0);
            };
            let known = is_known_command(&command);
            if known {
                events::push(Event::Command(command));
            }
            LRESULT(isize::from(known))
        }
        HEALTH_CHECK => {
            // Every few seconds, so a still screen notices it too.
            events::push(Event::CheckGpu);
            LRESULT(1)
        }
        // The mouse moved, anywhere (raw input, see `listen_to_mouse`).
        windows::Win32::UI::WindowsAndMessaging::WM_INPUT => {
            if !POINTER_PENDING.swap(true, Ordering::AcqRel) {
                events::push(Event::PointerMoved);
            }
            // SAFETY: Default handling frees the raw input.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_TIMER => {
            events::push(Event::Timer(wparam.0));
            LRESULT(0)
        }
        WM_HOTKEY => {
            events::push(Event::Hotkey(wparam.0 as i32));
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let area = if lparam.0 == 0 {
                String::new()
            } else {
                // SAFETY: For WM_SETTINGCHANGE, a non-null lparam is a string.
                unsafe {
                    PCWSTR(lparam.0 as *const u16)
                        .to_string()
                        .unwrap_or_default()
                }
            };
            events::push(Event::SettingChange {
                action: wparam.0 as u32,
                area,
            });
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            events::push(Event::DisplayChange);
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION | WM_CLOSE => {
            events::push(Event::Quit);
            LRESULT(0)
        }
        m if (WM_APP + 10..WM_APP + 60).contains(&m) => {
            events::push(Event::Service(m));
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            events::push(Event::TaskbarCreated);
            LRESULT(0)
        }
        m if m != 0 && m == CONFIG_CHANGED.load(Ordering::Relaxed) => {
            events::push(Event::Service(WM_CONFIG));
            LRESULT(0)
        }
        // SAFETY: Default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 || hwnd.is_invalid() {
        return;
    }
    match event {
        // Windows' volume or brightness indicator: hidden at once, and
        // Norbanner's sliders show the level instead.
        EVENT_OBJECT_SHOW if crate::flyouts::hide_if_indicator(hwnd) => {
            events::push(Event::Service(WM_SYSTEM_OSD));
        }
        EVENT_OBJECT_SHOW if crate::flyouts::hide_if_language_switcher(hwnd) => {
            events::push(Event::Service(WM_LANGUAGE));
        }
        EVENT_SYSTEM_FOREGROUND => events::push(Event::Foreground),
        EVENT_OBJECT_NAMECHANGE => {
            // SAFETY: Read-only query.
            if unsafe { GetForegroundWindow() } == hwnd {
                events::push(Event::Foreground);
            }
        }
        _ => events::push(Event::WindowsChanged),
    }
}

/// Whether the shell understands `command` (checked in the window procedure
/// so the sender gets an immediate answer).
pub fn is_known_command(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    matches!(
        words.as_slice(),
        ["drawers", "close"]
            | [
                "drawers",
                "toggle" | "open" | "close",
                "launcher" | "session" | "dashboard" | "wifi" | "bluetooth" | "battery"
            ]
            | [
                "launcher" | "session" | "dashboard",
                "toggle" | "open" | "close"
            ]
            | ["quit"]
            | ["reload"]
            | ["apps", "reload"]
            | ["wallpaper", "set", ..]
            | ["scheme", "variant" | "mode", _]
            | ["mpris", "playPause" | "next" | "previous"]
            | ["lyrics", "toggle"]
            | ["desktop", "edit", "on" | "off"]
            | ["workspace", _]
            | ["osd", "show" | "mixer"]
            | [
                "wifi" | "bluetooth" | "battery",
                "toggle" | "open" | "close"
            ]
            | ["update", "available" | "progress", _]
            | ["update", "installing" | "failed"]
    )
}

/// Ids of the lyrics source menu: automatic, each service after it, and
/// looking the song up again. Above those of the desktop widgets' menus.
const LYRICS_MENU: u32 = 900;
const LYRICS_AGAIN: u32 = 950;

/// How long an app started with Win+number may take to show a window
/// before pressing again starts it once more.
const APP_KEY_STARTING: Duration = Duration::from_secs(5);

/// Whether `app_id` was started by Win+number a moment ago and may still be
/// on its way: `last` is the last one started and when.
fn starting(last: Option<&(String, Instant)>, app_id: &str, now: Instant) -> bool {
    last.is_some_and(|(id, at)| {
        id == app_id && now.saturating_duration_since(*at) < APP_KEY_STARTING
    })
}

/// Whether a mouse button is down (its real state).
fn mouse_button_held() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    // SAFETY: Reads key states.
    [VK_LBUTTON, VK_RBUTTON]
        .into_iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
}

/// Whether the window at `point` (screen pixels) is an app's: not the
/// shell's, the desktop or the hidden taskbar.
fn belongs_to_an_app(point: POINT) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetClassNameW, WindowFromPoint,
    };
    // SAFETY: Read-only queries into a bounded local buffer.
    unsafe {
        let window = GetAncestor(WindowFromPoint(point), GA_ROOT);
        if window.0.is_null() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        if pid == std::process::id() {
            return false;
        }
        let mut name = [0u16; 64];
        let len = GetClassNameW(window, &mut name).max(0) as usize;
        let class = String::from_utf16_lossy(&name[..len]);
        !matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        )
    }
}

/// Moves the pointer to `point` (screen pixels) and clicks there.
fn click_at(point: POINT) {
    use windows::Win32::UI::{
        Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN,
            MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput,
        },
        WindowsAndMessaging::SetCursorPos,
    };
    let button = |flags: MOUSE_EVENT_FLAGS| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    // SAFETY: Moves our own pointer; the array lives for the call.
    unsafe {
        let _ = SetCursorPos(point.x, point.y);
        SendInput(
            &[button(MOUSEEVENTF_LEFTDOWN), button(MOUSEEVENTF_LEFTUP)],
            size_of::<INPUT>() as i32,
        );
    }
}

/// What identifies a song for its lyrics; `None` until the player has
/// reported its length.
fn song_of(track: &media::Track) -> Option<crate::lyrics::Song> {
    let length = track.timeline?.duration;
    Some(crate::lyrics::Song {
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        seconds: length.as_secs(),
    })
}

/// The monitors with their numbers, 1 on, in the order Windows names them
/// (`\\\\.\\DISPLAY1`…).
fn numbered(monitors: impl Iterator<Item = isize>) -> Vec<(isize, u32)> {
    let mut list: Vec<(isize, u32)> = monitors
        .map(|monitor| {
            let mut info = windows::Win32::Graphics::Gdi::MONITORINFOEXW::default();
            info.monitorInfo.cbSize =
                size_of::<windows::Win32::Graphics::Gdi::MONITORINFOEXW>() as u32;
            // SAFETY: The structure says its full size and outlives the call.
            let found = unsafe {
                GetMonitorInfoW(
                    HMONITOR(monitor as *mut _),
                    (&raw mut info).cast::<MONITORINFO>(),
                )
            };
            let name = String::from_utf16_lossy(&info.szDevice);
            let digits: String = name.chars().filter(char::is_ascii_digit).collect();
            let number = digits.parse().unwrap_or(u32::MAX);
            (monitor, if found.as_bool() { number } else { u32::MAX })
        })
        .collect();
    list.sort_by_key(|(_, number)| *number);
    for (place, (_, number)) in list.iter_mut().enumerate() {
        *number = place as u32 + 1;
    }
    list
}

fn monitors() -> Vec<displays::Monitor> {
    displays::list()
}

/// Gives `hwnd` the keyboard even though another app is in front: Windows
/// only lets the foreground thread do that, so borrow its input state.
pub(crate) fn take_focus(hwnd: HWND) {
    // SAFETY: Thread attachment is undone before returning.
    unsafe {
        let front = GetForegroundWindow();
        let front_thread = GetWindowThreadProcessId(front, None);
        let me = GetCurrentThreadId();
        let attached = front_thread != 0
            && front_thread != me
            && AttachThreadInput(me, front_thread, true).as_bool();
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() != hwnd {
            // Refused (the bare desktop in front does it): asked again as the
            // program behind the last input.
            shell_launcher::claim_input();
            let _ = SetForegroundWindow(hwnd);
        }
        // Refused again, the focus would be lost at once, and what was just
        // opened would close with it.
        if GetForegroundWindow() == hwnd {
            let _ = SetFocus(Some(hwnd));
        }
        if attached {
            let _ = AttachThreadInput(me, front_thread, false);
        }
    }
}

/// The wallpaper file and when it was written, to notice a new wallpaper
/// even when Windows reuses the same path.
fn wallpaper_stamp() -> Option<(PathBuf, Option<std::time::SystemTime>)> {
    let path = norbanner_shell::wallpaper::current()?;
    let written = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    Some((path, written))
}

fn wallpaper_result_is_current(current: u64, received: u64) -> bool {
    current == received
}

/// Whether a panel of Windows (Start, search, notifications) is in front.
fn windows_panel_in_front() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut class = [0u16; 64];
    // SAFETY: Read-only queries on the window in front.
    let len = unsafe { GetClassNameW(GetForegroundWindow(), &mut class) };
    String::from_utf16_lossy(&class[..len.max(0) as usize]) == "Windows.UI.Core.CoreWindow"
}

/// Whether Windows' Start menu is open. Start keeps its search box in
/// front, which is also what Win+S shows on its own: only Windows knows
/// which of the two it is.
fn start_menu_open() -> bool {
    use windows::Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::Shell::{AppVisibility, IAppVisibility},
    };
    // SAFETY: A read-only query; this thread has COM.
    unsafe {
        CoCreateInstance::<_, IAppVisibility>(&AppVisibility, None, CLSCTX_INPROC_SERVER)
            .and_then(|apps| apps.IsLauncherVisible())
            .is_ok_and(|shown| shown.as_bool())
    }
}

fn battery_click_outside(
    content: norbanner_core::geom::Rect,
    point: (f32, f32),
    action: Option<&Action>,
) -> bool {
    !content.contains(point.0, point.1) && action != Some(&Action::ToggleBattery)
}

/// Menu ids from here on put an app in an app folder (or take it out).
const FOLDER_ITEMS: u32 = 100;
/// Those from here on take it to another monitor (by its number).
const MONITOR_ITEMS: u32 = 50;

/// Whether the desktop item `id` can be let go at `drop`: the bar takes
/// programs, a folder any file or folder too (not the Recycle Bin and other
/// places of Windows, which have no path).
pub(super) fn lands(drop: BarDrop, id: &str) -> bool {
    match drop {
        BarDrop::Pins => pinnable_path(id),
        BarDrop::Folder(_) => !id.starts_with("::"),
    }
}

/// Whether a desktop item can be pinned to the bar: a program, a shortcut
/// or a script.
pub(super) fn pinnable_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".exe", ".lnk", ".url", ".bat", ".cmd"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// Whether a full-screen app (a game, a presentation) is in front: the
/// screen then shows it, not the wallpaper behind the card.
fn full_screen_app() -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::Shell::{
        QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowRect,
    };
    // SAFETY: plain queries; the monitor info is filled by Windows.
    unsafe {
        // Exclusive full screen and presentations are reported...
        if matches!(
            SHQueryUserNotificationState(),
            Ok(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
        ) {
            return true;
        }
        // ...but borderless full screen is not: a foreground window that
        // covers its monitor whole, and is not the desktop, the bar or one
        // of ours, counts as one.
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut class = [0u16; 64];
        let len = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Norbanner"
        ) {
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() {
            return false;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return false;
        }
        let m = info.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

/// The desktop layers, hidden for a capture and shown again when this goes
/// out of scope - even if the capture panics midway.
struct HiddenLayers {
    layers: Vec<isize>,
}

impl HiddenLayers {
    fn hide(layers: Vec<isize>) -> Self {
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
        for &layer in &layers {
            // SAFETY: Hides our own windows only.
            unsafe {
                let _ = ShowWindow(HWND(layer as *mut _), SW_HIDE);
            }
        }
        Self { layers }
    }
}

impl Drop for HiddenLayers {
    fn drop(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNOACTIVATE, ShowWindow};
        for &layer in &self.layers {
            // SAFETY: Shows our own windows only.
            unsafe {
                let _ = ShowWindow(HWND(layer as *mut _), SW_SHOWNOACTIVATE);
            }
        }
    }
}

/// The bar's logo: the image at `path` (any format Windows decodes, PNG
/// with transparency included), or Norbanner's own when empty or unreadable.
/// Requires COM on the calling thread.
fn load_logo(path: &str) -> Option<IconImage> {
    static BUNDLED: &[u8] = include_bytes!("../../../assets/brand/norbanner-1024.png");
    let path = path.trim();
    if !path.is_empty()
        && let Some(image) = norbanner_shell::wallpaper::thumbnail(std::path::Path::new(path), 256)
    {
        return Some(trim_transparent(image));
    }
    norbanner_shell::imagery::decode(BUNDLED, 128, 4_000_000)
}

/// Crops transparent margins (logos often come with a wide empty border),
/// keeping the result square so it centres in its slot.
fn trim_transparent(image: IconImage) -> IconImage {
    let (w, h) = (image.width as usize, image.height as usize);
    let alpha = |x: usize, y: usize| image.bgra[(y * w + x) * 4 + 3];
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if alpha(x, y) > 24 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x0 > x1 || y0 > y1 {
        return image;
    }
    // Square around the content's centre.
    let side = (x1 - x0 + 1).max(y1 - y0 + 1);
    let cx = (x0 + x1) / 2;
    let cy = (y0 + y1) / 2;
    let left = cx.saturating_sub(side / 2);
    let top = cy.saturating_sub(side / 2);
    let mut bgra = vec![0u8; side * side * 4];
    for y in 0..side {
        for x in 0..side {
            let (sx, sy) = (left + x, top + y);
            if sx < w && sy < h {
                let from = (sy * w + sx) * 4;
                let to = (y * side + x) * 4;
                bgra[to..to + 4].copy_from_slice(&image.bgra[from..from + 4]);
            }
        }
    }
    IconImage {
        width: side as u32,
        height: side as u32,
        bgra,
    }
}

/// Norbanner's Settings app, installed beside the shell.
fn settings_exe() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("norbanner-settings.exe")))
        .filter(|path| path.is_file())
}

/// In debug builds the Settings WebView needs the Vite server. When it is not
/// running, open the shell config directly instead of a dead localhost page.
fn settings_dev_server_available() -> bool {
    #[cfg(debug_assertions)]
    {
        let address = SocketAddr::from(([127, 0, 0, 1], 1420));
        TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok()
    }
    #[cfg(not(debug_assertions))]
    {
        true
    }
}

/// How long between background looks for a newer version.
const UPDATE_EVERY: Duration = Duration::from_secs(20 * 60 * 60);
/// How long without input counts as the user being away (an install
/// restarts the shell).
const UPDATE_IDLE: Duration = Duration::from_secs(5 * 60);

/// What the shell remembers about updates between runs: when Settings last
/// looked, and the version whose bubble the user closed. Kept beside
/// `shell.json` as two lines (Unix seconds, version).
#[derive(Debug, Default, PartialEq, Eq)]
struct UpdateCheck {
    last: Option<SystemTime>,
    dismissed: Option<String>,
    /// A newer version known to be out and not installed yet.
    pending: Option<String>,
    /// Until when the user put its bubble off ("Later").
    snoozed: Option<SystemTime>,
}

impl UpdateCheck {
    fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    fn parse(text: &str) -> Self {
        let mut lines = text.lines().map(str::trim);
        let last = lines
            .next()
            .and_then(|secs| secs.parse::<u64>().ok())
            .map(|secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs));
        let version = |line: Option<&str>| {
            line.filter(|version| !version.is_empty())
                .map(str::to_string)
        };
        let dismissed = version(lines.next());
        let pending = version(lines.next());
        let snoozed = lines
            .next()
            .and_then(|secs| secs.parse::<u64>().ok())
            .filter(|&secs| secs > 0)
            .map(|secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs));
        Self {
            last,
            dismissed,
            pending,
            snoozed,
        }
    }

    fn text(&self) -> String {
        let secs = |at: Option<SystemTime>| {
            at.and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_secs())
        };
        format!(
            "{}\n{}\n{}\n{}\n",
            secs(self.last),
            self.dismissed.as_deref().unwrap_or(""),
            self.pending.as_deref().unwrap_or(""),
            secs(self.snoozed),
        )
    }

    fn save(&self, path: &Path) {
        if let Err(error) = std::fs::write(path, self.text()) {
            norbanner_shell::log::line(&format!("could not save the update check: {error}"));
        }
    }

    /// Whether it is time to look again. A clock set back counts as due.
    fn due(&self, now: SystemTime) -> bool {
        self.last.is_none_or(|last| match now.duration_since(last) {
            Ok(since) => since >= UPDATE_EVERY,
            Err(_) => true,
        })
    }
}

/// How often Norbanner looks whether Wallpaper Engine started or closed.
const ENGINE_CHECK: Duration = Duration::from_secs(3);
/// How often the screen sample behind the glass is taken again.
const CAPTURE_REFRESH: Duration = Duration::from_secs(10);

/// How long "Later" puts the update bubble off.
const UPDATE_SNOOZE: Duration = Duration::from_secs(6 * 60 * 60);
/// How long the "updated" bubble stays.
const UPDATE_DONE_SHOWN: Duration = Duration::from_secs(12);

/// Whether version `a` is newer than `b` (`major.minor.patch`).
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.trim_start_matches('v')
            .split('.')
            .map(|n| n.parse().unwrap_or(0))
            .collect()
    };
    parts(a) > parts(b)
}

fn update_check_path(config_path: &Path) -> PathBuf {
    config_path.with_file_name("update-check.txt")
}

/// How long since the user last touched the keyboard or mouse.
fn idle_for() -> Duration {
    let mut info = windows::Win32::UI::Input::KeyboardAndMouse::LASTINPUTINFO {
        cbSize: size_of::<windows::Win32::UI::Input::KeyboardAndMouse::LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: Out-pointer is a valid local of the size given.
    unsafe {
        if !windows::Win32::UI::Input::KeyboardAndMouse::GetLastInputInfo(&raw mut info).as_bool() {
            return Duration::ZERO;
        }
        let now = windows::Win32::System::SystemInformation::GetTickCount();
        Duration::from_millis(u64::from(now.wrapping_sub(info.dwTime)))
    }
}

fn open_uri(uri: &str) {
    // SAFETY: The strings live for the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(uri),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Whether the pointer is on `bubble` (hanging off `edge`) or on the way
/// there from `button`, the bar icon it grows out of.
fn bubble_reached(
    pointer: Option<(f32, f32)>,
    bubble: norbanner_core::geom::Rect,
    button: Option<norbanner_core::geom::Rect>,
    edge: Edge,
) -> bool {
    let Some((x, y)) = pointer else {
        return false;
    };
    match edge {
        // The near side (toward the bar) is left open for the crossing.
        Edge::Left => x <= bubble.right() && y >= bubble.y && y <= bubble.bottom(),
        Edge::Right => x >= bubble.x && y >= bubble.y && y <= bubble.bottom(),
        Edge::Top => {
            x >= bubble.x
                && x <= bubble.right()
                && y >= button.map_or(bubble.y, |r| r.y)
                && y <= bubble.bottom()
        }
        Edge::Bottom => {
            x >= bubble.x
                && x <= bubble.right()
                && y >= bubble.y
                && y <= button.map_or(bubble.bottom(), |r| r.bottom())
        }
    }
}

/// What in the bar opens a bubble while the pointer rests on it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BarSpot {
    Tray,
    Power,
    App,
    Folder,
}

/// Whether `runas` can work on this app id: it needs a file behind it, and
/// packaged (Store) apps have none.
fn can_run_as_admin(id: &str) -> bool {
    id.contains(":\\")
}

/// Whether the bar's app `app_id` (a lowercase program path, or
/// `shell:AppsFolder\<id>`) is the player Windows names `source` ("Spotify.exe",
/// "Chrome", a Store app's id).
pub(crate) fn plays_from(app_id: &str, source: &str) -> bool {
    let id = app_id.to_lowercase();
    let source = source.to_lowercase();
    if id == format!("shell:appsfolder\\{source}") {
        return true;
    }
    // A Store app: the same package. Its window may be known by its program
    // path, where the version sits between the package's name and its
    // publisher (`…\windowsapps\spotifyab.spotifymusic_1.2.3_x64__zpdnek…\
    // spotify.exe`), or by the program's name alone.
    if let Some((family, app)) = source.split_once('!') {
        if id.contains(family) {
            return true;
        }
        if let Some((name, publisher)) = family.rsplit_once('_')
            && id.contains(&format!("{name}_"))
            && id.contains(&format!("__{publisher}"))
        {
            return true;
        }
        let leaf = id.rsplit(['\\', '/']).next().unwrap_or_default();
        return leaf.trim_end_matches(".exe") == app;
    }
    // A browser's web app when the player is the browser ("Brave" and
    // `shell:AppsFolder\Brave._crx_…`).
    if id.starts_with(&format!("shell:appsfolder\\{source}.")) {
        return true;
    }
    // A program: its file name, without ".exe"; a web app's id counts as
    // its browser's ("Brave._crx_…" plays in brave.exe).
    let leaf = id.rsplit(['\\', '/']).next().unwrap_or_default();
    let stem = |s: &str| s.split('.').next().unwrap_or_default().to_string();
    !leaf.is_empty() && stem(leaf) == stem(&source)
}

/// The text on the clipboard, if any.
fn clipboard_text(owner: HWND) -> Option<String> {
    use windows::Win32::System::DataExchange::GetClipboardData;
    // SAFETY: The clipboard is opened and closed here; the block is only
    // read while locked.
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let text = GetClipboardData(u32::from(CF_UNICODETEXT.0))
            .ok()
            .and_then(|data| {
                let block = windows::Win32::Foundation::HGLOBAL(data.0);
                let source = GlobalLock(block).cast::<u16>();
                if source.is_null() {
                    return None;
                }
                let mut len = 0;
                while *source.add(len) != 0 {
                    len += 1;
                }
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(source, len));
                let _ = GlobalUnlock(block);
                Some(text)
            });
        let _ = CloseClipboard();
        text
    }
}

fn copy_to_clipboard(owner: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: The global block is sized for the text and handed to the
    // clipboard, which then owns it.
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(block) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let target = GlobalLock(block).cast::<u16>();
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
                let _ = GlobalUnlock(block);
                let _ = SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(block.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

pub struct App {
    gpu: Gpu,
    control: HWND,
    screens: Vec<Screen>,
    /// Norbanner's desktop, one layer per screen (see `desk`).
    desks: Vec<crate::desktop::DesktopLayer>,
    /// The desktop is being edited.
    desk_editing: bool,
    /// How far each box is scrolled, by category key (not saved).
    fence_scroll: std::collections::BTreeMap<String, f32>,
    /// The notes widget being written in.
    desk_note: Option<usize>,
    /// The widget the editor's inspector shows.
    desk_focus: Option<usize>,
    /// The inspector: how far it is scrolled, its open list and how far
    /// that is.
    desk_panel_scroll: f32,
    desk_list: Option<crate::actions::DeskList>,
    desk_list_scroll: f32,
    /// The other mode's palette (light when the theme is dark, and the
    /// reverse), for widgets whose text sits right on the wallpaper.
    theme_other: Theme,
    /// What the Desktop folder holds, and when its folders last changed.
    desk_items: Vec<norbanner_shell::desktop_items::DesktopItem>,
    desk_items_stamp: Vec<Option<SystemTime>>,
    /// The selected desktop item, the last click on one (for double
    /// clicks) and an item being dragged.
    desk_selected: Vec<String>,
    /// A selection rectangle being drawn: its layer, corners, and what was
    /// selected before it.
    desk_band: Option<desk_icons::Band>,
    desk_click: Option<(Instant, String)>,
    desk_icon_drag: Option<desk_icons::IconDrag>,
    desk_fence_drag: Option<desk_icons::FenceDrag>,
    /// The item under the pointer and since when, and the one it left
    /// (for the hover effect to fade in and out).
    desk_hover: Option<(String, Instant)>,
    desk_hover_left: Option<(String, Instant)>,
    /// The desktop's animation timer runs, and how often.
    desk_anim: bool,
    desk_anim_ms: u32,
    /// When the drip liquid last moved on.
    drip_last: Option<Instant>,
    /// Follows Claude Code's logs between refreshes, on a worker.
    claude: Arc<std::sync::Mutex<norbanner_shell::claude_usage::Tracker>>,
    claude_busy: Arc<std::sync::atomic::AtomicBool>,
    config: Config,
    config_path: PathBuf,
    config_stamp: Option<SystemTime>,
    tokens: Tokens,
    theme: Theme,
    wallpaper_source: Option<u32>,
    /// Rejects wallpaper results from an older file change.
    wallpaper_generation: u64,
    /// The wallpaper whose subject is being looked for.
    subject_wanted: Option<u32>,
    /// Files to drag out of the shelf, once this event is handled.
    pub drag_out: Option<Vec<PathBuf>>,
    state: SystemState,
    launcher: LauncherState,
    session: SessionState,
    audio: Option<AudioWatch>,
    _network: Option<NetworkWatch>,
    bluetooth: Option<bluetooth::Monitor>,
    media: Option<media::Watch>,
    lyrics: Option<crate::lyrics::Fetcher>,
    /// Numbers the window pictures, for their image cache keys.
    preview_counter: u64,
    /// Whether the wave timer runs (an island shows a playing song).
    wave_running: bool,
    /// Timing corrections the user made per song this session, in ms.
    lyrics_offsets: std::collections::HashMap<crate::lyrics::Song, i32>,
    /// The app Win+number last started and when: while it has no window
    /// yet, pressing again must not start it once more.
    app_key_launch: Option<(String, Instant)>,
    desktops_watch: Option<RegistryWatch>,
    /// `Control Panel\Desktop`, where Windows records the wallpaper however
    /// it is changed (Settings, slideshow, Spotlight, another app).
    wallpaper_watch: Option<RegistryWatch>,
    /// Wallpaper Engine's folder, while it runs: its wallpaper decides the
    /// colours, and it changes without Windows' wallpaper changing.
    engine_watch: Option<FileWatch>,
    /// The wallpaper Wallpaper Engine showed when the colours were last
    /// made.
    engine_wallpaper: Option<PathBuf>,
    /// When Wallpaper Engine's running was last looked at.
    engine_checked: Instant,
    captured_at: Instant,
    /// The sound's analysis, while a song plays and something shows it.
    spectrum: Option<norbanner_shell::spectrum::Spectrum>,
    /// When the open dashboard was last redrawn for what moves in it.
    dashboard_tick: Instant,
    /// When the mouse last moved, when the pointer was last looked at, and
    /// whether a look is due shortly.
    pointer_seen: Instant,
    pointer_polled: Option<Instant>,
    pointer_timer: bool,
    /// Whether the pointer poll runs now.
    poll_running: bool,
    /// When to give back the memory that opening things took: a while after
    /// the last of them closed.
    rest_at: Option<Instant>,
    /// The next wallpaper read must not be skipped as unchanged.
    wallpaper_forced: bool,
    /// The wallpaper the colours and the glass were last made from: its
    /// path and when the file was written.
    wallpaper_stamp: Option<(PathBuf, Option<std::time::SystemTime>)>,
    window_desktops: Option<WindowDesktops>,
    tracker: WindowTracker,
    sampler: Sampler,
    hooks: Hooks,
    win_hooks: Vec<HWINEVENTHOOK>,
    work_tx: Sender<Work>,
    work_rx: Receiver<Work>,
    brightness_tx: Option<Sender<(isize, Option<f32>)>>,
    /// When Settings last looked for a newer version in the background,
    /// and the version whose bubble the user closed.
    update_check: UpdateCheck,
    /// When the "updated" bubble came out.
    update_done: Option<Instant>,
    /// When a lost work-area reservation was last put back (at most every
    /// few seconds, so Windows and the shell never fight over it).
    reservation_repaired: Option<Instant>,
    /// When the reservation was put back lately, and until when putting it
    /// back is paused after a fight.
    reservation_repairs: Vec<Instant>,
    reservation_paused: Option<Instant>,
    /// Receives the notification area's icons while the shell replaces the
    /// taskbar, so the background apps bubble can press them.
    tray_host: Option<crate::tray_host::TrayHost>,
    /// The screen whose window has the keyboard (launcher/session open).
    keyboard: Option<isize>,
    /// Whether media timeline updates are subscribed (only while a
    /// dashboard shows the progress arc).
    media_progress: bool,
    /// Windows to bring forward once the switch to their desktop lands.
    pending_activation: Option<(usize, Vec<isize>)>,
    /// Apps pinned to Windows' taskbar: always in the bar, first.
    pins: Vec<norbanner_shell::pins::Pin>,
    /// The window in front before the launcher took the keyboard, for
    /// tools (clipboard history, emoji) that act on it.
    previous_front: isize,
    /// Looks left at the panel of Windows in front (see `TIMER_START`).
    start_checks: u8,
    /// The last app in front: opening, Start puts windows of its own there.
    last_app: isize,
    /// When the launcher took the place of Start (see `START_GRACE`).
    start_replaced: Option<Instant>,
    /// The keyboard language just asked for, and the window it was asked of.
    language_asked: Option<(norbanner_shell::keyboard::Context, isize)>,
    /// When each app and window was first seen, so the bar keeps them in
    /// opening order instead of Windows' most-recently-used order.
    first_seen: std::collections::HashMap<String, u64>,
    window_seen: std::collections::HashMap<isize, u64>,
    seen_counter: u64,
    /// When the mixer's apps were last asked for, and whether the answer
    /// is still on its way.
    mixer_asked: Option<Instant>,
    mixer_pending: bool,
    /// Asks the mixer's worker to look again, or to change an app's level.
    mixer_tx: Option<Sender<MixerJob>>,
    /// The mixer's microphone test, while it runs.
    mic_test: Option<norbanner_shell::audio_devices::MicTest>,
    /// The session action waiting for the Game Over to end.
    after_overlay: Option<shell_session::Action>,
    /// When the Wi-Fi panel last asked for a scan.
    wifi_scanned: Option<Instant>,
    /// The weather error most recently written to the shell log.
    weather_error_logged: Option<String>,
    /// When the Bluetooth panel last looked.
    bluetooth_looked: Option<Instant>,
    pub quit: bool,
    /// Quitting because the graphics card went away: the guard brings the
    /// shell back.
    pub gpu_lost: bool,
    /// Quitting to go back to Windows: the taskbar is given back and File
    /// Explorer restarted on the way out.
    return_to_windows: bool,
    /// The app folder the launcher's `>folder` renames, when asked from
    /// its menu; a new folder otherwise.
    renaming_folder: Option<usize>,
    /// The animated wallpaper playing behind the desktop, if any.
    live: Option<crate::live_wallpaper::Live>,
    /// The launcher commands with a shortcut (id, keys), in the order they
    /// were registered, and the shortcuts Windows refused.
    shortcuts: Vec<(String, String)>,
    shortcuts_taken: Vec<String>,
    /// The picture being set in Windows now: shown before it answers.
    wall_setting: Option<PathBuf>,
    /// Since when the wallpaper's picture is being read.
    wall_reading: Option<Instant>,
    /// Whether liquid glass was on when the colours were last worked out.
    liquid: bool,
    /// When the music last redrew the frame and the bar.
    music_tick: Instant,
}

impl App {
    /// `recovered`: the guard brings it back after a failure, so it returns
    /// quietly, without the intro over what the user was doing.
    pub fn new(recovered: bool) -> Result<Self> {
        let config_path = norbanner_config::default_path();
        let (config, error) = norbanner_config::load_or_default(&config_path);
        if let Some(error) = error {
            norbanner_shell::log::line(&format!("{error}; using defaults"));
        }
        strings::set_language(config.general.language);
        paint::with_cache(|cache| {
            cache.sans = config.appearance.font.family.sans.clone();
            cache.mono = config.appearance.font.family.mono.clone();
        });
        let gpu = Gpu::new()?;
        screen::register_class()?;
        // SAFETY: Registers the control class and creates its hidden
        // window; registered message ids are process-wide constants.
        let control = unsafe {
            let instance = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(control_proc),
                hInstance: instance.into(),
                lpszClassName: shell_link::WINDOW_CLASS,
                ..Default::default()
            });
            TASKBAR_CREATED.store(
                RegisterWindowMessageW(w!("TaskbarCreated")),
                Ordering::Relaxed,
            );
            CONFIG_CHANGED.store(
                RegisterWindowMessageW(shell_link::CONFIG_CHANGED),
                Ordering::Relaxed,
            );
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                shell_link::WINDOW_CLASS,
                w!("Norbanner"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .context("could not create the control window")?
        };
        let (work_tx, work_rx) = mpsc::channel();
        let tokens = Tokens::new(&config);
        let mut app = Self {
            gpu,
            control,
            screens: Vec::new(),
            desks: Vec::new(),
            desk_editing: false,
            fence_scroll: std::collections::BTreeMap::new(),
            desk_note: None,
            desk_focus: None,
            desk_panel_scroll: 0.0,
            desk_list: None,
            desk_list_scroll: 0.0,
            theme_other: Theme::default(),
            desk_items: Vec::new(),
            desk_items_stamp: Vec::new(),
            desk_selected: Vec::new(),
            desk_band: None,
            desk_click: None,
            desk_icon_drag: None,
            desk_fence_drag: None,
            desk_hover: None,
            desk_hover_left: None,
            desk_anim: false,
            desk_anim_ms: 0,
            drip_last: None,
            claude: Arc::default(),
            claude_busy: Arc::default(),
            tokens,
            theme: Theme::default(),
            wallpaper_source: None,
            wallpaper_generation: 0,
            subject_wanted: None,
            drag_out: None,
            state: SystemState {
                shelf: crate::shelf::Shelf::load(),
                ..Default::default()
            },
            launcher: LauncherState::default(),
            session: SessionState::default(),
            audio: AudioWatch::new(control.0 as isize, WM_AUDIO),
            _network: NetworkWatch::new(control.0 as isize, WM_NETWORK),
            bluetooth: bluetooth::Monitor::new(control.0 as isize, WM_BLUETOOTH).ok(),
            media: media::Watch::start(control, WM_MEDIA),
            lyrics: crate::lyrics::Fetcher::start(control, WM_LYRICS),
            lyrics_offsets: std::collections::HashMap::new(),
            app_key_launch: None,
            preview_counter: 0,
            wave_running: false,
            desktops_watch: RegistryWatch::new(
                desktops::WATCH_KEY,
                true,
                control.0 as isize,
                WM_DESKTOPS,
            ),
            wallpaper_watch: RegistryWatch::new(
                w!(r"Control Panel\Desktop"),
                false,
                control.0 as isize,
                WM_WALLPAPER,
            ),
            engine_watch: None,
            engine_wallpaper: None,
            engine_checked: Instant::now(),
            captured_at: Instant::now(),
            spectrum: None,
            dashboard_tick: Instant::now(),
            pointer_seen: Instant::now(),
            pointer_polled: None,
            pointer_timer: false,
            poll_running: false,
            rest_at: Some(Instant::now() + REST_AFTER),
            wallpaper_forced: false,
            wallpaper_stamp: wallpaper_stamp(),
            window_desktops: WindowDesktops::new(),
            tracker: WindowTracker::default(),
            sampler: Sampler::default(),
            hooks: Hooks::new(control),
            win_hooks: Vec::new(),
            work_tx,
            work_rx,
            brightness_tx: None,
            update_check: UpdateCheck::load(&update_check_path(&config_path)),
            update_done: None,
            reservation_repaired: None,
            reservation_repairs: Vec::new(),
            reservation_paused: None,
            tray_host: None,
            keyboard: None,
            media_progress: false,
            pending_activation: None,
            pins: Vec::new(),
            previous_front: 0,
            start_checks: 0,
            last_app: 0,
            start_replaced: None,
            language_asked: None,
            first_seen: std::collections::HashMap::new(),
            window_seen: std::collections::HashMap::new(),
            seen_counter: 0,
            mixer_asked: None,
            mixer_pending: false,
            mixer_tx: None,
            mic_test: None,
            after_overlay: None,
            wifi_scanned: None,
            weather_error_logged: None,
            bluetooth_looked: None,
            quit: false,
            gpu_lost: false,
            return_to_windows: false,
            renaming_folder: None,
            live: None,
            shortcuts: Vec::new(),
            shortcuts_taken: Vec::new(),
            wall_setting: None,
            wall_reading: None,
            liquid: false,
            music_tick: Instant::now(),
            config_stamp: std::fs::metadata(&config_path)
                .and_then(|m| m.modified())
                .ok(),
            config_path,
            config,
        };
        app.state.started = Some(Instant::now());
        app.state.user_name = norbanner_shell::user::display_name();
        app.state.icons.start(control);
        app.install_win_events();
        app.configure_hotkeys();
        crate::flyouts::set_enabled(app.config.osd.enabled);
        hotkeys::set_volume_keys(app.config.osd.enabled && app.audio.is_some());
        app.update_language_key();
        if app.config.general.replace_taskbar {
            taskbar::take_over();
            app.tray_host = crate::tray_host::TrayHost::start();
        }
        app.sync_screens()?;
        app.sync_desks();
        app.refresh_all();
        app.start_workers();
        app.recompute_theme();
        // SAFETY: Timers on our own window. The quick ones (the poll, the
        // avatar's beat) run only while needed: see `keep_polling`.
        unsafe {
            SetTimer(Some(control), TIMER_SECOND, 1000, None);
        }
        listen_to_mouse(control);
        app.reserve_space();
        // Notes live apart from their widgets; widgets' text joins them.
        app.state.notes = crate::notes::Notes::load();
        app.adopt_notes();
        app.request_shelf_thumbs();
        app.resume_update();
        // Wallpaper Engine, if it already runs, has the desktop's wallpaper.
        let engine = norbanner_shell::wallpaper::engine_showing();
        if engine.is_some() {
            app.engine_changed(engine);
        }
        // The intro covers the screens while everything else settles.
        if app.config.appearance.startup_animation && !recovered {
            app.state.overlay = Some(crate::modules::overlay::Overlay::star_play());
            crate::hotkeys::set_star_play(true);
        }
        Ok(app)
    }

    fn install_win_events(&mut self) {
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
            // Dragged somewhere, maybe another monitor.
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
        ];
        let _ = (EVENT_OBJECT_DESTROY, EVENT_OBJECT_SHOW);
        for (min, max) in ranges {
            // SAFETY: Out-of-context hooks call back on this thread's
            // message loop; removed in Drop.
            let hook = unsafe {
                SetWinEventHook(
                    min,
                    max,
                    None,
                    Some(win_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if !hook.is_invalid() {
                self.win_hooks.push(hook);
            }
        }
    }

    fn start_workers(&mut self) {
        crate::pace::watch();
        let control = self.control.0 as isize;
        let notify = move || {
            // SAFETY: Posting to a possibly destroyed window is harmless.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(HWND(control as *mut _)),
                    WM_WORKER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        };
        self.load_backdrop(self.wallpaper_generation);
        // Apps, the account picture and the logo, once.
        let tx = self.work_tx.clone();
        let logo_path = self.config.bar.logo.clone();
        let own_pins = self.config.bar.pins.clone();
        let _ = thread::Builder::new()
            .name("catalogue".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                if let Some(logo) = load_logo(&logo_path) {
                    let _ = tx.send(Work::Logo(logo));
                }
                if let Some(avatar) = norbanner_shell::user::picture()
                    .and_then(|p| norbanner_shell::wallpaper::thumbnail(&p, 160))
                {
                    let _ = tx.send(Work::Avatar(avatar));
                }
                notify();
                let apps = norbanner_shell::apps::list();
                // The bar's own pins once it has them, else the taskbar's.
                let pins = match &own_pins {
                    Some(ids) => norbanner_shell::pins::configured(ids),
                    None => norbanner_shell::pins::taskbar(&apps),
                };
                let used = norbanner_shell::userassist::scores(&apps);
                let _ = tx.send(Work::Apps(apps, pins, used));
                notify();
            });
        // Brightness over DDC/CI is slow: one worker owns it.
        let (btx, brx) = mpsc::channel::<(isize, Option<f32>)>();
        let tx = self.work_tx.clone();
        let monitors: Vec<isize> = self.screens.iter().map(|s| s.monitor).collect();
        let spawned = thread::Builder::new()
            .name("brightness".into())
            .spawn(move || {
                for monitor in monitors {
                    if let Some(value) = norbanner_shell::brightness::get(monitor) {
                        let _ = tx.send(Work::Brightness(monitor, value));
                        notify();
                    }
                }
                while let Ok(first) = brx.recv() {
                    // Only the latest request of each kind per screen in a
                    // burst matters: a drag's last value, one read per
                    // screen (all of them are asked at once).
                    let mut burst = vec![first];
                    while let Ok(next) = brx.try_recv() {
                        burst.retain(|&(monitor, request): &(isize, Option<f32>)| {
                            monitor != next.0 || request.is_some() != next.1.is_some()
                        });
                        burst.push(next);
                    }
                    for (monitor, request) in burst {
                        match request {
                            Some(value) => {
                                norbanner_shell::brightness::set(monitor, value);
                            }
                            None => {
                                if let Some(value) = norbanner_shell::brightness::get(monitor) {
                                    let _ = tx.send(Work::Brightness(monitor, value));
                                    notify();
                                }
                            }
                        }
                    }
                }
            });
        if spawned.is_ok() {
            self.brightness_tx = Some(btx);
        }
        // The volume mixer: one worker owns its audio sessions, so a drag
        // never waits on COM in the UI thread nor starts a thread per look.
        let (mtx, mrx) = mpsc::channel::<MixerJob>();
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let spawned = thread::Builder::new().name("mixer".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let mut mixer = norbanner_shell::mixer::MixerControl::new();
            while let Ok(first) = mrx.recv() {
                // Everything already waiting goes in the same batch. A drag
                // can send many levels; only the last one matters.
                let mut batch = vec![first];
                while let Ok(next) = mrx.try_recv() {
                    batch.push(next);
                }
                let mut levels: HashMap<String, f32> = HashMap::new();
                let mut mutes: HashMap<String, bool> = HashMap::new();
                let mut refresh = false;
                for job in batch {
                    match job {
                        MixerJob::Refresh => refresh = true,
                        MixerJob::SetLevel(path, level) => {
                            levels.insert(path, level);
                        }
                        MixerJob::SetMute(path, muted) => {
                            mutes.insert(path, muted);
                        }
                    }
                }
                // Levels first: setting one above zero unmutes it, then the
                // newest explicit mute (if any) has the last word.
                for (path, level) in &levels {
                    mixer.set_level(path, *level);
                }
                for (path, muted) in &mutes {
                    mixer.set_mute(path, *muted);
                }
                if refresh {
                    use norbanner_shell::audio_devices::{Flow, list};
                    let _ = tx.send(Work::Mixer(mixer.apps()));
                    let _ = tx.send(Work::AudioDevices(list(Flow::Output), list(Flow::Input)));
                    // SAFETY: Posting to a possibly destroyed window is harmless.
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(HWND(control as *mut _)),
                            WM_WORKER,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
        });
        if spawned.is_ok() {
            self.mixer_tx = Some(mtx);
        }
    }

    /// Follows a new wallpaper: the colours (when they come from it) and the
    /// launcher's glass are made again from it. Unless `force`, does nothing
    /// when the wallpaper file is the same as last time.
    fn wallpaper_changed(&mut self, force: bool) {
        // The picture being set is already on its way.
        if self.wall_setting.is_some() {
            return;
        }
        let stamp = wallpaper_stamp();
        // Wallpaper Engine's choice too: it rewrites its settings file for
        // many reasons, and only a new wallpaper there counts.
        let engine = if self.state.engine {
            norbanner_shell::wallpaper::engine()
        } else {
            None
        };
        let engine_same = engine == self.engine_wallpaper;
        if stamp == self.wallpaper_stamp && engine_same && !force {
            return;
        }
        self.engine_wallpaper = engine;
        self.wallpaper_stamp = stamp;
        self.read_wallpaper();
    }

    /// Reads the wallpaper again. The picture and the colours shown stay
    /// until the new ones are ready.
    fn read_wallpaper(&mut self) {
        self.wallpaper_generation = self.wallpaper_generation.wrapping_add(1);
        self.wall_reading = Some(Instant::now());
        self.load_backdrop(self.wallpaper_generation);
    }

    /// Reads the wallpaper once, off the UI thread, for all that needs it:
    /// the desktop and the lens (sharp), the frosted glass (blurred) and the
    /// theme (its colours).
    fn load_backdrop(&self, generation: u64) {
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        // The desktop shows the wallpaper itself, at the largest screen's
        // size - and the liquid glass lens needs it sharp even when a
        // wallpaper program draws its own.
        let needed = self.config.desktop.enabled || self.config.theme.liquid_glass;
        let full_side = needed.then(|| {
            self.screens
                .iter()
                .map(|s| (s.rect.right - s.rect.left).max(s.rect.bottom - s.rect.top))
                .max()
                .unwrap_or(1920)
                .max(640) as u32
        });
        // The screen itself is the source when the desktop does not paint
        // the wallpaper: a wallpaper program draws its own picture, and a
        // preview can look nothing like it.
        let from_screen = self.samples_screen();
        let rect = self
            .screens
            .iter()
            .find(|s| s.rect.left == 0 && s.rect.top == 0)
            .or(self.screens.first())
            .map_or(windows::Win32::Foundation::RECT::default(), |s| s.rect);
        // Our own layers, out of the way while the screen is captured.
        let files = self.wallpaper_files();
        let layers: Vec<isize> = if from_screen {
            self.desks.iter().map(|desk| desk.hwnd.0 as isize).collect()
        } else {
            Vec::new()
        };
        let _ = thread::Builder::new()
            .name("backdrop".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                use norbanner_shell::wallpaper;
                let sharp = if from_screen {
                    // A game in front is not what is behind the card: keep
                    // the last picture instead of photographing it.
                    if full_screen_app() {
                        return;
                    }
                    let layers = HiddenLayers::hide(layers);
                    std::thread::sleep(Duration::from_millis(120));
                    // The capture is of this rect: scale it to its own
                    // size, not the largest monitor's.
                    let side = (rect.right - rect.left)
                        .max(rect.bottom - rect.top)
                        .max(640) as u32;
                    let captured = wallpaper::capture(rect, side);
                    drop(layers);
                    captured
                } else {
                    // A file that cannot be read (a scene of Wallpaper
                    // Engine's, a damaged one) leaves its place to the next.
                    files().iter().find_map(|path| match full_side {
                        Some(side) => wallpaper::full(path, side),
                        None => wallpaper::thumbnail(path, 360),
                    })
                };
                let glass = sharp.map(|sharp| {
                    let small = crate::backdrop::shrink(&sharp, 360);
                    let colours = crate::backdrop::shrink(&small, 128);
                    let pixels = wallpaper::pixels_of(&colours);
                    if let Some(source) = norbanner_theme::source_from_pixels(&pixels) {
                        let _ = tx.send(Work::Theme(generation, source));
                    }
                    if from_screen || full_side.is_some() {
                        let _ = tx.send(Work::Wallpaper(generation, sharp));
                    }
                    wake(control);
                    small
                });
                let Some(mut image) = glass else {
                    return;
                };
                let radius = (image.width.max(image.height) / 30).max(2) as usize;
                crate::backdrop::blur(&mut image, radius);
                let _ = tx.send(Work::Backdrop(generation, image));
                wake(control);
            });
    }

    /// Rebuilds the colour scheme from the configured source.
    fn recompute_theme(&mut self) {
        let dark = self.is_dark();
        let variant = Variant::ALL
            .into_iter()
            .find(|v| v.id() == self.config.theme.variant)
            .unwrap_or_default();
        let source = match self.config.theme.source {
            // Read with the wallpaper's picture, whatever the source is.
            SchemeSource::Wallpaper => self.wallpaper_source,
            SchemeSource::Accent => system::accent_color()
                .map(|[r, g, b]| (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)),
            SchemeSource::Custom => norbanner_config::parse_hex(&self.config.theme.source_color),
        }
        .unwrap_or(norbanner_theme::DEFAULT_SOURCE);
        self.theme = Theme::from_source(source, dark, variant);
        self.theme_other = Theme::from_source(source, !dark, variant);
        if self.config.theme.liquid_glass {
            self.theme.palette = self.theme.palette.liquid(dark);
            self.theme_other.palette = self.theme_other.palette.liquid(!dark);
        }
        // The glass bends the sharp wallpaper, which is otherwise loaded
        // only for Norbanner's own desktop.
        if self.config.theme.liquid_glass != self.liquid {
            self.liquid = self.config.theme.liquid_glass;
            if self.liquid && self.state.wallpaper.is_none() {
                self.load_backdrop(self.wallpaper_generation);
            }
        }
        self.mark_all_dirty();
    }

    fn mark_all_dirty(&mut self) {
        for screen in &mut self.screens {
            screen.dirty = true;
        }
        self.mark_desks_dirty();
    }
    /// Creates, moves or removes screens to match the monitors.
    fn sync_screens(&mut self) -> Result<()> {
        let monitors = monitors();
        let rects: Vec<RECT> = monitors.iter().map(displays::Monitor::rect).collect();
        self.screens
            .retain(|s| monitors.iter().any(|m| m.key == s.monitor));
        for monitor in monitors {
            let rect = monitor.rect();
            if let Some(screen) = self.screens.iter_mut().find(|s| s.monitor == monitor.key) {
                screen.monitor_id.clone_from(&monitor.id);
                screen.primary = monitor.primary;
                if screen.rect != rect || (screen.scale - monitor.scale).abs() > f32::EPSILON {
                    screen.relocate(&self.gpu, rect, monitor.scale)?;
                }
            } else {
                let mut screen = Screen::new(&self.gpu, monitor.key, rect, monitor.scale)?;
                screen.monitor_id = monitor.id;
                screen.primary = monitor.primary;
                self.screens.push(screen);
            }
        }
        // Which edges another monitor continues past.
        for screen in &mut self.screens {
            let r = screen.rect;
            let overlaps_v = |o: &RECT| o.top < r.bottom && o.bottom > r.top;
            let overlaps_h = |o: &RECT| o.left < r.right && o.right > r.left;
            screen.right_shared = rects.iter().any(|o| o.left == r.right && overlaps_v(o));
            screen.left_shared = rects.iter().any(|o| o.right == r.left && overlaps_v(o));
            screen.top_shared = rects.iter().any(|o| o.bottom == r.top && overlaps_h(o));
        }
        self.state.monitors = numbered(self.screens.iter().map(|s| s.monitor));
        self.apply_bar_monitors();
        Ok(())
    }

    /// Applies `bar.monitors` to the screens: which ones draw, hit-test and
    /// reserve the bar. Returns whether any screen changed.
    fn apply_bar_monitors(&mut self) -> bool {
        let monitors: Vec<(&str, bool)> = self
            .screens
            .iter()
            .map(|s| (s.monitor_id.as_str(), s.primary))
            .collect();
        let shown = self.config.bar.monitors.visible(&monitors);
        let mut changed = false;
        for (screen, &show) in self.screens.iter_mut().zip(&shown) {
            if screen.show_bar != show {
                screen.show_bar = show;
                screen.dirty = true;
                changed = true;
            }
            if !show {
                screen.bar_hovered = false;
                screen.bar_state.clear();
                if screen.bar_drop.is_some() || screen.desk_ghost.is_some() {
                    screen.bar_drop = None;
                    screen.desk_ghost = None;
                    screen.dirty = true;
                }
            }
        }
        if changed {
            self.mark_desks_dirty();
        }
        changed
    }

    /// Whether the screen at `monitor` shows the bar.
    fn screen_shows_bar(&self, monitor: isize) -> bool {
        self.screens
            .iter()
            .find(|s| s.monitor == monitor)
            .is_some_and(|s| s.show_bar)
    }

    /// Keeps maximized windows inside the frame.
    fn reserve_space(&mut self) {
        self.reserve_space_with(false);
    }

    /// Reserves the bar and frame along every monitor's edges (its work area), or
    /// releases them when `general.reserveSpace` is off.
    fn reserve_space_with(&mut self, force: bool) {
        let enabled = self.config.general.reserve_space;
        let border = self.config.border.thickness;
        for screen in &mut self.screens {
            let t = Tokens::for_scale(&self.config, screen.scale);
            let bar = if screen.show_bar && self.config.bar.persistent {
                bar::width(t.bar_inner, border, t.padding.small)
            } else {
                border
            };
            // Only the strip under the bar itself stacks above another bar
            // sharing the edge; the frame's other strips yield to it.
            let bar_edge = (screen.show_bar && self.config.bar.persistent).then_some(
                match self.config.bar.side {
                    Side::Left => norbanner_shell::appbar::Edge::Left,
                    Side::Right => norbanner_shell::appbar::Edge::Right,
                    Side::Top => norbanner_shell::appbar::Edge::Top,
                    Side::Bottom => norbanner_shell::appbar::Edge::Bottom,
                },
            );
            let s = screen.scale;
            let px = |v: f32| (v * s).round() as i32;
            let reserve = enabled.then(|| Reserve {
                left: px(match self.config.bar.side {
                    Side::Left => bar,
                    _ => border,
                }),
                top: px(match self.config.bar.side {
                    Side::Top => bar,
                    _ => border,
                }),
                right: px(match self.config.bar.side {
                    Side::Right => bar,
                    _ => border,
                }),
                bottom: px(match self.config.bar.side {
                    Side::Bottom => bar,
                    _ => border,
                }),
            });
            screen.exclusive.set(screen.rect, reserve, bar_edge, force);
        }
    }

    /// Puts the bar's and frame's reservation back on screens where Windows
    /// dropped it, and lays the desktop out again inside it.
    fn repair_reservation(&mut self) {
        // Setting the work area is cheap, so it goes back almost at once;
        // but a program that keeps resetting it gets its way for a minute
        // rather than a fight.
        let now = Instant::now();
        if !self.config.general.reserve_space {
            return;
        }
        // Strips another AppBar pushed inward go back to the edge once that
        // bar's window is gone; while it still holds the edge this asks and
        // does nothing.
        let mut reseated = false;
        for screen in &mut self.screens {
            reseated |= screen.exclusive.reseat();
        }
        if reseated {
            for desk in &mut self.desks {
                desk.dirty = true;
            }
        }
        if self
            .reservation_repaired
            .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
            || self.reservation_paused.is_some_and(|until| now < until)
        {
            return;
        }
        let lost: Vec<usize> = (0..self.screens.len())
            .filter(|&i| !self.screens[i].exclusive.holds())
            .collect();
        if lost.is_empty() {
            return;
        }
        norbanner_shell::log::line(&format!(
            "Windows dropped the space reserved for the bar on {} screen(s); reserving it again",
            lost.len()
        ));
        self.reservation_repaired = Some(now);
        self.reservation_repairs
            .retain(|at| now.duration_since(*at) < Duration::from_secs(30));
        self.reservation_repairs.push(now);
        if self.reservation_repairs.len() > 6 {
            norbanner_shell::log::line(
                "another program keeps resetting the work area; leaving it for a minute",
            );
            self.reservation_repairs.clear();
            self.reservation_paused = Some(now + Duration::from_secs(60));
            return;
        }
        self.reserve_space_with(true);
        for desk in &mut self.desks {
            desk.dirty = true;
        }
    }

    fn refresh_all(&mut self) {
        self.state.clock = Clock::now();
        self.state.battery = system::battery();
        self.state.network = Some(norbanner_shell::status::network());
        self.state.bluetooth = self.bluetooth.as_ref().map(bluetooth::Monitor::is_on);
        self.state.volume = self.audio.as_mut().and_then(AudioWatch::volume);
        self.state.media = self.media.as_ref().and_then(media::Watch::snapshot);
        self.update_ambient();
        self.refresh_keyboard();
        self.refresh_lock_keys();
        self.refresh_desktops();
        self.refresh_active();
    }

    fn refresh_lock_keys(&mut self) {
        // SAFETY: Read-only key state.
        unsafe {
            self.state.caps_lock = GetKeyState(i32::from(VK_CAPITAL.0)) & 1 != 0;
            self.state.num_lock = GetKeyState(i32::from(VK_NUMLOCK.0)) & 1 != 0;
        }
    }

    fn refresh_desktops(&mut self) {
        self.state.desktops = desktops::read();
        let count = self.state.desktops.list.len();
        let mut apps: Vec<Vec<DesktopApp>> = vec![Vec::new(); count];
        for window in self.tracker.list_with_workspaces(true) {
            let index = self
                .window_desktops
                .as_ref()
                .and_then(|d| d.desktop_of(window.hwnd))
                .and_then(|id| self.state.desktops.list.iter().position(|d| d.id == id))
                .unwrap_or(self.state.desktops.current);
            let Some(list) = apps.get_mut(index) else {
                continue;
            };
            match list.iter_mut().find(|app| app.app_id == window.app_id) {
                Some(app) => app.windows.push(window.hwnd),
                None => list.push(DesktopApp {
                    app_id: window.app_id.clone(),
                    windows: vec![window.hwnd],
                    ..Default::default()
                }),
            }
        }
        // Stable order: apps (and each app's windows) where they first
        // appeared; switching between them never reshuffles the bar.
        let mut alive_apps = std::collections::HashSet::new();
        let mut alive_windows = std::collections::HashSet::new();
        for list in &mut apps {
            for app in list.iter_mut() {
                alive_apps.insert(app.app_id.clone());
                for &hwnd in &app.windows {
                    alive_windows.insert(hwnd);
                    if !self.window_seen.contains_key(&hwnd) {
                        self.seen_counter += 1;
                        self.window_seen.insert(hwnd, self.seen_counter);
                    }
                }
                if !self.first_seen.contains_key(&app.app_id) {
                    self.seen_counter += 1;
                    self.first_seen
                        .insert(app.app_id.clone(), self.seen_counter);
                }
                app.windows
                    .sort_by_key(|hwnd| self.window_seen.get(hwnd).copied().unwrap_or(u64::MAX));
            }
            list.sort_by_key(|app| {
                self.first_seen
                    .get(&app.app_id)
                    .copied()
                    .unwrap_or(u64::MAX)
            });
        }
        // Forget what closed, so an app reopened later goes to the end.
        self.first_seen.retain(|id, _| alive_apps.contains(id));
        self.window_seen
            .retain(|hwnd, _| alive_windows.contains(hwnd));
        // The taskbar's pins lead the current desktop, open or not, as on
        // Windows' taskbar; the other open apps follow.
        if let Some(list) = apps.get_mut(self.state.desktops.current) {
            let mut front: Vec<DesktopApp> = Vec::new();
            for pin in &self.pins {
                match list.iter().position(|app| pin.owns(&app.app_id)) {
                    Some(i) => front.push(DesktopApp {
                        pinned: true,
                        ..list.remove(i)
                    }),
                    None => front.push(DesktopApp {
                        app_id: pin.id.clone(),
                        pinned: true,
                        ..Default::default()
                    }),
                }
            }
            front.append(list);
            *list = front;
        }
        for list in &apps {
            for app in list {
                let _ = self.state.icons.get(&app.app_id);
            }
        }
        if let Some((desktop, windows)) = self.pending_activation.take() {
            if self.state.desktops.current == desktop {
                shell_launcher::activate(&windows);
            } else {
                self.pending_activation = Some((desktop, windows));
            }
        }
        self.state.desktop_apps = apps;
        self.state.window_monitors = self.window_monitors();
        self.sync_window_panels();
        self.mark_all_dirty();
    }

    /// The monitor each app window is on now. A minimized one is on none: it
    /// stays where it was last seen, or where it will come back.
    fn window_monitors(&self) -> HashMap<isize, isize> {
        use windows::Win32::Graphics::Gdi::{
            MONITOR_DEFAULTTONEAREST, MonitorFromRect, MonitorFromWindow,
        };
        let known = |monitor: &isize| self.state.monitors.iter().any(|(m, _)| m == monitor);
        let windows = self.state.desktop_apps.iter().flatten();
        windows
            .flat_map(|app| app.windows.iter().copied())
            .filter_map(|key| {
                let hwnd = HWND(key as *mut _);
                // SAFETY: Read-only queries; a closed window has no monitor.
                let monitor = unsafe {
                    if windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool() {
                        let last = self.state.window_monitors.get(&key).copied();
                        last.filter(known).or_else(|| {
                            let rect = tracker::normal_rect(key)?;
                            Some(MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST).0 as isize)
                        })
                    } else {
                        Some(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST).0 as isize)
                    }
                };
                Some((key, monitor.filter(known)?))
            })
            .collect()
    }

    /// Keeps each open windows panel in step with the app's windows: a
    /// closed window leaves its list, and the panel closes with the app's
    /// last window. Pictures of windows that closed are dropped.
    fn sync_window_panels(&mut self) {
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        let state = &self.state;
        let config = &self.config;
        let find = |app_id: &str, monitor: isize| {
            state
                .bar_apps(config, monitor)
                .into_iter()
                .flatten()
                .find(|app| app.app_id == app_id && !app.windows.is_empty())
        };
        for screen in &mut self.screens {
            let Some((rect, shown)) = screen.window_app.clone() else {
                continue;
            };
            match find(&shown.app_id, screen.monitor) {
                Some(app) => {
                    if app.windows != shown.windows {
                        screen.window_app = Some((rect, app));
                        screen.dirty = true;
                    }
                }
                None => {
                    screen.windows.set(false, scale, now);
                    screen.dirty = true;
                }
            }
        }
        let alive: std::collections::HashSet<isize> = self
            .state
            .desktop_apps
            .iter()
            .flatten()
            .flat_map(|app| app.windows.iter().copied())
            .collect();
        self.state.previews.retain(|hwnd, (key, _)| {
            let keep = alive.contains(hwnd);
            if !keep {
                paint::forget_image(*key);
            }
            keep
        });
    }

    /// Finds the apps running in the background, off the UI thread.
    fn request_tray(&self) {
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("tray".into()).spawn(move || {
            // SAFETY: COM for this worker thread only (icons decode with WIC).
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let _ = tx.send(Work::Tray(norbanner_shell::tray_apps::running()));
            // SAFETY: As in `start_workers`.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(HWND(control as *mut _)),
                    WM_WORKER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    /// Asks for the mixer's apps off the UI thread: every second while the
    /// mixer is open, every two and a half while its slider shows, and every
    /// six seconds otherwise (so the list is ready when it opens).
    fn mixer_tick(&mut self) {
        if !self.config.osd.enabled || !self.config.osd.enable_mixer || self.mixer_pending {
            return;
        }
        let now = Instant::now();
        let open = self.screens.iter().any(|s| s.mixer.wanted);
        let shown = self.screens.iter().any(|s| s.osd.wanted);
        let every = Duration::from_millis(if open {
            1000
        } else if shown {
            2500
        } else {
            6000
        });
        if self
            .mixer_asked
            .is_some_and(|asked| now.duration_since(asked) < every)
        {
            return;
        }
        self.request_mixer_refresh(now);
    }

    /// Sends one refresh of the mixer's apps and sound devices. The worker
    /// coalesces it with whatever else is already waiting.
    fn request_mixer_refresh(&mut self, now: Instant) {
        if !self.config.osd.enabled || !self.config.osd.enable_mixer {
            return;
        }
        let Some(tx) = &self.mixer_tx else {
            return;
        };
        self.mixer_asked = Some(now);
        self.mixer_pending = true;
        let _ = tx.send(MixerJob::Refresh);
    }

    /// Sends an app's level or mute change to the mixer's worker, without
    /// waiting for COM in the UI thread.
    fn mixer_job(&self, job: MixerJob) {
        if let Some(tx) = &self.mixer_tx {
            let _ = tx.send(job);
        }
    }

    /// Marks the screens that show the mixer (or its volume slider) for
    /// redrawing. A change in the apps' list does not touch the other screens.
    fn mark_mixer_dirty(&mut self) {
        for screen in &mut self.screens {
            if screen.mixer.wanted || screen.osd.wanted {
                screen.dirty = true;
            }
        }
    }

    /// Takes pictures of `windows` for the windows panel, off the UI thread.
    fn request_previews(&self, windows: Vec<isize>) {
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new()
            .name("previews".into())
            .spawn(move || {
                let pictures = windows
                    .into_iter()
                    .map(|hwnd| (hwnd, crate::previews::capture(hwnd)))
                    .collect();
                let _ = tx.send(Work::Previews(pictures));
                // SAFETY: As in `start_workers`.
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(HWND(control as *mut _)),
                        WM_WORKER,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
    }

    fn refresh_active(&mut self) {
        let foreground = tracker::foreground_window();
        let own = self.screens.iter().any(|s| s.id() == foreground)
            || foreground == self.control.0 as isize;
        if own {
            return;
        }
        // Straight from the window: one just opened may not be listed yet.
        // SAFETY: Read-only queries on the window in front.
        let tool = unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                GWL_EXSTYLE, GetWindowLongW, WS_EX_TOOLWINDOW,
            };
            GetWindowLongW(HWND(foreground as *mut _), GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
        };
        if !tool && !windows_panel_in_front() && !tracker::title(foreground).is_empty() {
            self.last_app = foreground;
        }
        let tracked = self
            .tracker
            .list()
            .into_iter()
            .find(|w| w.hwnd == foreground);
        self.state.active = tracked.map(|w| ActiveWindow {
            hwnd: w.hwnd,
            title: tracker::title(w.hwnd),
            app_id: w.app_id,
        });
        if let Some(active) = &self.state.active {
            let _ = self.state.icons.get(&active.app_id);
        }
        for screen in &mut self.screens {
            let fullscreen = tracker::foreground_is_fullscreen(screen.rect);
            screen.set_fullscreen(fullscreen, self.config.appearance.anim(), Instant::now());
        }
        self.see_maximized();
        self.mark_all_dirty();
    }

    /// Which screens have a maximized window: the frame covers its square
    /// corners.
    fn see_maximized(&mut self) {
        use windows::Win32::{
            Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow},
            UI::WindowsAndMessaging::IsZoomed,
        };
        let monitors: Vec<isize> = self
            .tracker
            .list()
            .into_iter()
            .filter(|w| !w.minimized)
            .map(|w| HWND(w.hwnd as *mut _))
            // SAFETY: Read-only queries; a closed window answers no.
            .filter(|&w| unsafe { IsZoomed(w) }.as_bool())
            .map(|w| unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) }.0 as isize)
            .collect();
        let mut changed = false;
        for screen in &mut self.screens {
            let filled = monitors.contains(&screen.monitor);
            if screen.filled != filled {
                screen.filled = filled;
                screen.dirty = true;
                changed |= filled;
            }
        }
        if changed {
            self.look_at_corners();
        }
    }

    /// Reads, off the UI thread, the colours beside the corners of the hole
    /// where a maximized window fills it. Over a moving wallpaper they stand
    /// for the picture there is none of, where the window's square corners
    /// are covered.
    fn look_at_corners(&self) {
        if crate::ui::still_wallpaper(&self.config, &self.state) {
            return;
        }
        let holes: Vec<(isize, [i32; 4])> = self
            .screens
            .iter()
            .filter(|s| s.filled && s.scene.inner.w > 0.0)
            .map(|s| {
                let hole = s.scene.inner.scale(s.scale);
                let (x, y) = (s.rect.left as f32, s.rect.top as f32);
                let edges = [x + hole.x, y + hole.y, x + hole.right(), y + hole.bottom()];
                (s.monitor, edges.map(|v| v.round() as i32))
            })
            .collect();
        if holes.is_empty() || full_screen_app() {
            return;
        }
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new()
            .name("corners".into())
            .spawn(move || {
                let read = holes
                    .into_iter()
                    .map(|(monitor, [left, top, right, bottom])| {
                        let colours = [
                            (left, top, -1, -1),
                            (right, top, 1, -1),
                            (left, bottom, -1, 1),
                            (right, bottom, 1, 1),
                        ]
                        .map(|(x, y, dx, dy)| {
                            // On the frame: past the corner, and along each side.
                            let places = [
                                (x + dx * 3, y + dy * 3),
                                (x + dx * 3, y - dy * 8),
                                (x - dx * 8, y + dy * 3),
                            ];
                            norbanner_shell::wallpaper::colour_at(&places)
                                .map_or([0.0; 4], |[r, g, b]| [r, g, b, 1.0])
                        });
                        (monitor, colours)
                    })
                    .collect();
                let _ = tx.send(Work::Corners(read));
                wake(control);
            });
    }

    fn reload_config(&mut self) {
        let (config, error) = norbanner_config::load_or_default(&self.config_path);
        if let Some(error) = error {
            norbanner_shell::log::line(&format!("{error}; keeping the previous configuration"));
            return;
        }
        let theme_changed = config.theme != self.config.theme;
        if config.bar.logo != self.config.bar.logo {
            let tx = self.work_tx.clone();
            let control = self.control.0 as isize;
            let path = config.bar.logo.clone();
            let _ = thread::Builder::new().name("logo".into()).spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                if let Some(logo) = load_logo(&path) {
                    let _ = tx.send(Work::Logo(logo));
                    // SAFETY: Posting to a possibly destroyed window is harmless.
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(HWND(control as *mut _)),
                            WM_WORKER,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        }
        if config.bar.pins != self.config.bar.pins {
            self.rebuild_pins(config.bar.pins.clone());
        }
        let desktop_changed = config.desktop != self.config.desktop;
        // What is on the desktop, and how the shell reads it.
        let wallpaper = |c: &Config| {
            let d = &c.desktop;
            (
                d.enabled,
                d.wallpaper,
                d.sample_screen,
                d.live_wallpaper.clone(),
            )
        };
        let wallpaper_changed = wallpaper(&config) != wallpaper(&self.config);
        self.config = config;
        if !self.config.session.confirm_power && self.state.confirm_power.take().is_some() {
            self.release_confirm_focus();
        }
        // Which screens show the bar may have changed; do it before the
        // reservation below so a screen that lost its bar gets the space back.
        self.apply_bar_monitors();
        if desktop_changed {
            self.desk_note = None;
            self.sync_desks();
        }
        if wallpaper_changed {
            self.read_wallpaper();
            self.sync_live();
        }
        self.config_stamp = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified())
            .ok();
        self.tokens = Tokens::new(&self.config);
        strings::set_language(self.config.general.language);
        paint::with_cache(|cache| {
            cache.sans = self.config.appearance.font.family.sans.clone();
            cache.mono = self.config.appearance.font.family.mono.clone();
            cache.clear_fonts();
        });
        self.configure_hotkeys();
        crate::flyouts::set_enabled(self.config.osd.enabled);
        hotkeys::set_volume_keys(self.config.osd.enabled && self.audio.is_some());
        self.update_language_key();
        if self.config.general.replace_taskbar {
            taskbar::take_over();
            if self.tray_host.is_none() {
                self.tray_host = crate::tray_host::TrayHost::start();
            }
        } else {
            self.tray_host = None;
            taskbar::give_back();
        }
        if theme_changed {
            self.recompute_theme();
        }
        self.launcher.refresh(&self.state.apps, &self.config);
        self.reserve_space();
        self.mark_all_dirty();
    }

    /// Registers the shortcuts of the settings, and says which could not be.
    fn configure_hotkeys(&mut self) {
        let launcher = &self.config.launcher;
        // Only those of commands there are: the place among them is the id.
        self.shortcuts = launcher
            .shortcuts
            .iter()
            .filter(|(id, _)| crate::modules::launcher::by_id(id, &self.config).is_some())
            .map(|(id, keys)| (id.clone(), keys.clone()))
            .collect();
        let keys: Vec<&str> = self.shortcuts.iter().map(|(_, k)| k.as_str()).collect();
        let taken = self
            .hooks
            .configure(&launcher.hotkey, &self.config.session.hotkey, &keys);
        // Once for each: saving other settings must not repeat it.
        if !taken.is_empty() && taken != self.shortcuts_taken {
            self.tell(
                crate::modules::notice::Kind::Failed,
                strings::word("shortcut_taken"),
                &strings::word("shortcut_taken_body").replace("{}", &taken.join(", ")),
            );
        }
        self.shortcuts_taken = taken;
    }

    /// A command's shortcut: it runs, or the launcher opens on it when it
    /// asks for something more.
    fn run_shortcut(&mut self, place: usize) {
        use crate::modules::launcher::{Kind, by_id};
        let Some((id, _)) = self.shortcuts.get(place).cloned() else {
            return;
        };
        // Straight to the next language, as Win+Space does.
        if id == "keyboard" {
            return self.handle(Event::LanguageKey(1));
        }
        let Some(item) = by_id(&id, &self.config) else {
            return;
        };
        match item.kind {
            Kind::Complete(command) => {
                // Pressed again, it closes what it opened.
                let typed = format!("{}{command}", self.config.launcher.action_prefix);
                if self.screens.iter().any(|s| s.launcher.wanted) && self.launcher.query == typed {
                    self.toggle_launcher();
                } else {
                    self.open_launcher_at(&command);
                }
            }
            Kind::Run(action) => self.perform(action),
            Kind::App(_) | Kind::Calc(_) => {}
        }
    }

    /// Lists the apps again (a plugin was installed or removed).
    fn reload_apps(&self) {
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let own_pins = self.config.bar.pins.clone();
        let _ = thread::Builder::new().name("apps".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let apps = norbanner_shell::apps::list();
            let pins = match &own_pins {
                Some(ids) => norbanner_shell::pins::configured(ids),
                None => norbanner_shell::pins::taskbar(&apps),
            };
            let used = norbanner_shell::userassist::scores(&apps);
            let _ = tx.send(Work::Apps(apps, pins, used));
            wake(control);
        });
    }

    fn save_config(&mut self, edit: impl FnOnce(&mut Config)) {
        let mut config = self.config.clone();
        edit(&mut config);
        match norbanner_config::update(&self.config_path, |mut saved| {
            saved.theme = config.theme.clone();
            saved.dashboard.lyrics = config.dashboard.lyrics;
            saved.bar.pins.clone_from(&config.bar.pins);
            saved.bar.folders.clone_from(&config.bar.folders);
            // The bar's menu swaps the app icons and the app's name.
            saved.bar.entries.clone_from(&config.bar.entries);
            saved.launcher.settings_seen = config.launcher.settings_seen;
            // The wallpapers folder, chosen from the gallery.
            saved
                .paths
                .wallpaper_dir
                .clone_from(&config.paths.wallpaper_dir);
            // The neon frame's switch (the desktop's menu, `>neon`).
            saved.appearance.neon_frame = config.appearance.neon_frame;
            // The desktop is the shell's to keep (widgets, icon places).
            saved.desktop.widgets.clone_from(&config.desktop.widgets);
            saved.desktop.icons = config.desktop.icons;
            saved.desktop.arrange.clone_from(&config.desktop.arrange);
            saved.desktop.fences.clone_from(&config.desktop.fences);
            saved
                .desktop
                .live_wallpaper
                .clone_from(&config.desktop.live_wallpaper);
            // Each arrangement of screens keeps its widgets; this one's are
            // always the current ones.
            saved.desktop.layouts.clone_from(&config.desktop.layouts);
            saved
                .desktop
                .layout_key
                .clone_from(&config.desktop.layout_key);
            if !config.desktop.layout_key.is_empty() {
                saved.desktop.layouts.insert(
                    config.desktop.layout_key.clone(),
                    config.desktop.widgets.clone(),
                );
            }
            saved
                .desktop
                .icon_categories
                .clone_from(&config.desktop.icon_categories);
            saved
                .desktop
                .icon_cells
                .clone_from(&config.desktop.icon_cells);
            saved
        }) {
            Ok(saved) => {
                self.config.desktop.widgets = saved.desktop.widgets;
                self.config.desktop.icons = saved.desktop.icons;
                self.config.desktop.arrange = saved.desktop.arrange;
                self.config.desktop.fences = saved.desktop.fences;
                self.config.desktop.live_wallpaper = saved.desktop.live_wallpaper;
                self.config.desktop.layouts = saved.desktop.layouts;
                self.config.desktop.layout_key = saved.desktop.layout_key;
                self.config.desktop.icon_categories = saved.desktop.icon_categories;
                self.config.desktop.icon_cells = saved.desktop.icon_cells;
                self.config.theme = saved.theme;
                self.config.dashboard.lyrics = saved.dashboard.lyrics;
                self.config.bar.pins = saved.bar.pins;
                self.config.bar.folders = saved.bar.folders;
                self.config.bar.entries = saved.bar.entries;
                self.config.launcher.settings_seen = saved.launcher.settings_seen;
                self.config.paths.wallpaper_dir = saved.paths.wallpaper_dir;
                self.config.appearance.neon_frame = saved.appearance.neon_frame;
            }
            Err(error) => {
                norbanner_shell::log::line(&format!("could not save the configuration: {error}"));
                self.config.theme = config.theme;
                self.config.dashboard.lyrics = config.dashboard.lyrics;
                self.config.bar.pins = config.bar.pins;
                self.config.bar.folders = config.bar.folders;
                self.config.bar.entries = config.bar.entries;
                self.config.launcher.settings_seen = config.launcher.settings_seen;
                self.config.paths.wallpaper_dir = config.paths.wallpaper_dir;
                self.config.appearance.neon_frame = config.appearance.neon_frame;
                self.config.desktop.widgets = config.desktop.widgets;
                self.config.desktop.icons = config.desktop.icons;
                self.config.desktop.live_wallpaper = config.desktop.live_wallpaper;
                self.config.desktop.icon_cells = config.desktop.icon_cells;
                self.config.desktop.layouts = config.desktop.layouts;
                self.config.desktop.layout_key = config.desktop.layout_key;
            }
        }
        self.config_stamp = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified())
            .ok();
    }

    /// Uses `pins` as the bar's pins: they lead the bar and the launcher.
    fn set_pins(&mut self, pins: Vec<norbanner_shell::pins::Pin>) {
        self.launcher.taskbar = pins.iter().map(|p| p.id.clone()).collect();
        self.pins = pins;
        self.refresh_desktops();
        self.launcher.refresh(&self.state.apps, &self.config);
        self.mark_all_dirty();
    }

    /// A pinned app dragged along the bar: past a few pixels it is a drag,
    /// and it swaps places with the pinned app under the pointer.
    fn drag_pin(&mut self, i: usize, lx: f32, ly: f32) {
        let vertical = matches!(self.config.bar.side, Side::Left | Side::Right);
        let screen = &mut self.screens[i];
        let Some(mut drag) = screen.pin_drag else {
            return;
        };
        if !drag.moving {
            let (dx, dy) = (lx - drag.from.0, ly - drag.from.1);
            if dx * dx + dy * dy < 36.0 {
                return;
            }
            // A drag now: the press opens nothing on release.
            drag.moving = true;
            screen.pressed = None;
        }
        // The pinned tile under the pointer, along the bar (the pointer
        // may wander off the bar sideways).
        let target = screen
            .bar_state
            .app_tiles
            .iter()
            .find(|(tile, _)| {
                if vertical {
                    ly >= tile.y && ly <= tile.bottom()
                } else {
                    lx >= tile.x && lx <= tile.right()
                }
            })
            .and_then(|(_, app)| self.pins.iter().position(|p| p.owns(&app.app_id)));
        let moved = match target {
            Some(to) if to != drag.index && drag.index < self.pins.len() => {
                let pin = self.pins.remove(drag.index);
                self.pins.insert(to, pin);
                drag.index = to;
                true
            }
            _ => false,
        };
        self.screens[i].pin_drag = Some(drag);
        if moved {
            self.launcher.taskbar = self.pins.iter().map(|p| p.id.clone()).collect();
            self.refresh_desktops();
            self.mark_all_dirty();
        }
    }

    /// Saves `pins` as the bar's own list.
    fn store_pins(&mut self, pins: &[norbanner_shell::pins::Pin]) {
        let ids: Vec<String> = pins.iter().map(|p| p.id.clone()).collect();
        self.save_config(|c| c.bar.pins = Some(ids));
    }

    /// Rebuilds the pins for `bar.pins` off the UI thread (they resolve
    /// shortcuts).
    fn rebuild_pins(&self, ids: Option<Vec<String>>) {
        let tx = self.work_tx.clone();
        let apps = Arc::clone(&self.state.apps);
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("pins".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let pins = match &ids {
                Some(ids) => norbanner_shell::pins::configured(ids),
                None => norbanner_shell::pins::taskbar(&apps),
            };
            let _ = tx.send(Work::Pins(pins));
            wake(control);
        });
    }

    /// Pins the app `app_id` (an app's id or a window's) to the bar, or
    /// unpins it. The first change starts the bar's own list from the pins
    /// it showed, which were the Windows taskbar's.
    fn toggle_pin(&mut self, app_id: &str) {
        if let Some(i) = self
            .pins
            .iter()
            .position(|p| p.id.eq_ignore_ascii_case(app_id) || p.owns(app_id))
        {
            let mut pins = self.pins.clone();
            pins.remove(i);
            self.store_pins(&pins);
            self.set_pins(pins);
            return;
        }
        let tx = self.work_tx.clone();
        let apps = Arc::clone(&self.state.apps);
        let app_id = app_id.to_string();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("pin".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let id = norbanner_shell::pins::app_for_window(&apps, &app_id);
            let _ = tx.send(Work::Pinned(norbanner_shell::pins::Pin::new(&id)));
            wake(control);
        });
    }

    /// Pins an app by its id (a launcher entry), unless it already is.
    fn pin_app(&mut self, app_id: &str) {
        let pinned = self
            .pins
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case(app_id) || p.owns(app_id));
        if !pinned {
            self.toggle_pin(app_id);
        }
    }

    /// Opens the launcher on `>folder ` to name a new app folder, or the
    /// folder at `rename` (its name already typed).
    fn ask_folder_name(&mut self, rename: Option<usize>) {
        let name = rename
            .and_then(|k| self.config.bar.folders.get(k))
            .map(|f| f.name.clone())
            .unwrap_or_default();
        self.renaming_folder = rename;
        self.open_launcher_at(&format!("folder {name}"));
    }

    /// Puts the app `app_id` in the folder at `k`, or takes it out.
    fn toggle_in_folder(&mut self, k: usize, app_id: &str) {
        let _ = self.state.icons.get(app_id);
        let app_id = app_id.to_string();
        self.save_config(|c| {
            if let Some(folder) = c.bar.folders.get_mut(k) {
                match folder
                    .apps
                    .iter()
                    .position(|a| a.eq_ignore_ascii_case(&app_id))
                {
                    Some(n) => {
                        folder.apps.remove(n);
                    }
                    None => folder.apps.push(app_id),
                }
            }
        });
        self.mark_all_dirty();
    }

    /// Puts the app `app_id` in the folder at `k`, unless it is there.
    pub(super) fn add_to_folder(&mut self, k: usize, app_id: &str) {
        let there = self
            .config
            .bar
            .folders
            .get(k)
            .is_none_or(|f| f.apps.iter().any(|a| a.eq_ignore_ascii_case(app_id)));
        if !there {
            self.toggle_in_folder(k, app_id);
        }
    }

    /// The menu entries putting `app_id` in each app folder or taking it out,
    /// with ids from `FOLDER_ITEMS`.
    fn folder_entries(&self, app_id: &str) -> Vec<(u32, String)> {
        self.config
            .bar
            .folders
            .iter()
            .enumerate()
            .map(|(k, f)| {
                let inside = f.apps.iter().any(|a| a.eq_ignore_ascii_case(app_id));
                let label = strings::word(if inside {
                    "folder_remove"
                } else {
                    "folder_add"
                })
                .replace("{}", &format!("«{}»", f.name));
                (FOLDER_ITEMS + k as u32, label)
            })
            .collect()
    }

    /// The right-click menu of an app folder in the bar: rename or delete it.
    fn folder_menu(&mut self, i: usize, k: usize, x: i32, y: i32) {
        use crate::menu::Entry;
        const RENAME: u32 = 1;
        const DELETE: u32 = 2;
        let entries = vec![
            Entry::Icon(
                RENAME,
                strings::word("folder_rename").into(),
                crate::icons::EDIT,
            ),
            Entry::Separator,
            Entry::Icon(
                DELETE,
                strings::word("folder_delete").into(),
                crate::icons::DELETE,
            ),
        ];
        let screen = &self.screens[i];
        let (owner, left, top) = (screen.hwnd, screen.rect.left, screen.rect.top);
        match crate::menu::show_entries(self.menu_ctx(), owner, left + x, top + y, &entries) {
            Some(RENAME) => self.ask_folder_name(Some(k)),
            Some(DELETE) => {
                for screen in &mut self.screens {
                    screen.folder.set(false, 1.0, Instant::now());
                    screen.bar_state.folder_open = None;
                }
                self.save_config(|c| {
                    if k < c.bar.folders.len() {
                        c.bar.folders.remove(k);
                    }
                });
            }
            _ => {}
        }
        self.mark_all_dirty();
    }

    /// Follows an app dragged out of the launcher, or desktop items dragged
    /// over the bar: past a small threshold it is a drag, and the bar lights
    /// up while the pointer is over it.
    fn drag_to_bar(&mut self, i: usize, lx: f32, ly: f32) {
        let side = self.config.bar.side;
        let desk_ids = self
            .desk_icon_drag
            .as_ref()
            .filter(|d| d.moved)
            .map(|d| d.ids.clone());
        let screen = &mut self.screens[i];
        let mut held = false;
        if let Some(drag) = screen.launch_drag.as_mut() {
            drag.at = (lx, ly);
            let (dx, dy) = (lx - drag.from.0, ly - drag.from.1);
            if !drag.moving && dx * dx + dy * dy > 36.0 {
                drag.moving = true;
                // A drag is not a click: the launcher item is not run.
                screen.pressed = None;
            }
            held |= drag.moving;
            if drag.moving {
                screen.dirty = true;
            }
        }
        let lit = screen.drop_at(lx, ly, side).filter(|drop| {
            held || desk_ids
                .as_ref()
                .is_some_and(|ids| ids.iter().any(|id| lands(*drop, id)))
        });
        if lit != screen.bar_drop {
            screen.bar_drop = lit;
            screen.dirty = true;
        }
    }

    /// A file pressed on the shelf and moved a little: the main loop hands
    /// it to Windows' drag and drop.
    fn drag_from_shelf(&mut self, i: usize, lx: f32, ly: f32) {
        let screen = &mut self.screens[i];
        let moved = screen.shelf_drag.as_ref().is_some_and(|d| {
            let (dx, dy) = (lx - d.from.0, ly - d.from.1);
            dx * dx + dy * dy > 36.0
        });
        if !moved {
            return;
        }
        // Not a click any more, and the window must let the pointer through
        // to whatever is under it.
        screen.pressed = None;
        let Some(drag) = screen.shelf_drag.take() else {
            return;
        };
        if drag.path.exists() {
            self.drag_out = Some(vec![drag.path]);
        } else {
            // Deleted or moved since: nothing to take out.
            self.perform(Action::ShelfRemove(drag.path));
        }
    }

    /// The files dragged out were let go somewhere (or the drag was given
    /// up).
    pub fn drag_ended(&mut self) {
        self.state.shelf.receiving = false;
        self.poll_pointer();
        self.mark_all_dirty();
    }

    /// Reads the shelf's pictures that are not there yet, on a worker.
    fn request_shelf_thumbs(&mut self) {
        let shelf = &self.state.shelf;
        let wanted: Vec<PathBuf> = shelf
            .items
            .iter()
            .filter(|p| crate::shelf::is_picture(p) && !shelf.thumbs.contains_key(*p))
            .cloned()
            .collect();
        if wanted.is_empty() {
            return;
        }
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new()
            .name("shelf-thumbs".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                for path in wanted {
                    let image = norbanner_shell::wallpaper::thumbnail(&path, 128);
                    let _ = tx.send(Work::ShelfThumb(path, image));
                    wake(control);
                }
            });
    }

    /// Lets desktop items go on the bar: pinned, or put in the folder.
    pub(super) fn drop_on_bar(&mut self, drop: BarDrop, ids: &[String]) {
        for id in ids.iter().filter(|id| lands(drop, id)) {
            match drop {
                BarDrop::Folder(k) => self.add_to_folder(k, id),
                BarDrop::Pins => self.pin_path(id),
            }
        }
    }

    /// Pins a program or shortcut chosen by its path (a game's launcher),
    /// unless it already is.
    pub(super) fn pin_path(&mut self, path: &str) {
        if self
            .pins
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case(path) || p.owns(path))
        {
            return;
        }
        let tx = self.work_tx.clone();
        let path = path.to_string();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("pin".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let _ = tx.send(Work::Pinned(norbanner_shell::pins::Pin::new(&path)));
            wake(control);
        });
    }

    /// The right-click menu of the app under the pointer, in the bar or the
    /// launcher: pin or unpin it, open another window, close its windows.
    /// (`lx`, `ly`) is the pointer in logical pixels, (`x`, `y`) in the
    /// screen window's pixels.
    fn app_menu(&mut self, i: usize, lx: f32, ly: f32, x: i32, y: i32) {
        use crate::modules::launcher::Kind;
        const PIN: u32 = 1;
        const NEW: u32 = 2;
        const CLOSE: u32 = 3;
        const END: u32 = 5;
        const BRING: u32 = 6;
        let screen = &self.screens[i];
        let tile = screen
            .bar_state
            .app_tiles
            .iter()
            .find(|(rect, _)| rect.contains(lx, ly))
            .map(|(_, app)| app.clone());
        let on_lyrics = screen
            .hit_at(lx, ly, |k| {
                matches!(k, HitKind::Scroll(Action::LyricsOffset(_)))
            })
            .is_some();
        if tile.is_none() && on_lyrics {
            return self.lyrics_menu(i, x, y);
        }
        let mut from_launcher = false;
        let mut elsewhere = Vec::new();
        let (app_id, windows) = match tile {
            Some(app) => {
                elsewhere = app.elsewhere;
                (app.app_id, app.windows)
            }
            None => {
                let action = screen
                    .hit_at(lx, ly, |k| matches!(k, HitKind::Click(_)))
                    .and_then(|h| match &h.kind {
                        HitKind::Click(action) => Some(action.clone()),
                        _ => None,
                    });
                match action {
                    Some(Action::OpenTrayApp(path)) => {
                        return self.tray_menu(i, &path, x, y);
                    }
                    Some(Action::OpenFolder(crate::modules::bar::MORE)) => return,
                    // One of the apps the bar has no room for.
                    Some(action @ Action::ActivateApp { .. }) => {
                        let hidden = &screen.bar_state.hidden;
                        match hidden.iter().find(|(d, app)| app.action(*d) == action) {
                            Some((_, app)) => {
                                elsewhere.clone_from(&app.elsewhere);
                                (app.app_id.clone(), app.windows.clone())
                            }
                            None => return,
                        }
                    }
                    Some(Action::OpenFolder(k)) => {
                        return self.folder_menu(i, k, x, y);
                    }
                    Some(Action::Launch(id)) => (id, Vec::new()),
                    Some(Action::LauncherApp(id)) => {
                        from_launcher = true;
                        (id, Vec::new())
                    }
                    Some(Action::LauncherRun(n)) => match self.launcher.items.get(n) {
                        Some(item) => match &item.kind {
                            Kind::App(id) => {
                                from_launcher = true;
                                (id.clone(), Vec::new())
                            }
                            _ => return,
                        },
                        None => return,
                    },
                    Some(_) => return,
                    None => {
                        // The launcher's empty space is not the bar: the
                        // Start menu offers nothing there.
                        if screen.launcher.wanted {
                            return;
                        }
                        // Nothing under the pointer: the menu Windows'
                        // taskbar offers on a right-click of empty space.
                        const TASK_MANAGER: u32 = 1;
                        const PIN_SHORTCUT: u32 = 2;
                        const SWAP: u32 = 3;
                        let s = strings::text();
                        let mut items: Vec<crate::menu::Item> =
                            vec![Some((PIN_SHORTCUT, strings::word("pin_shortcut")))];
                        let shows = |id: &str| {
                            self.config
                                .bar
                                .entries
                                .iter()
                                .any(|e| e.id == id && e.enabled)
                        };
                        if shows("workspaces") && shows("activeWindow") {
                            items.push(Some((SWAP, strings::word("swap_apps_name"))));
                        }
                        items.push(Some((TASK_MANAGER, s.task_manager)));
                        let (owner, left, top) = (screen.hwnd, screen.rect.left, screen.rect.top);
                        match crate::menu::show(self.menu_ctx(), owner, left + x, top + y, &items) {
                            Some(TASK_MANAGER) => self.perform(Action::TaskManager),
                            // The app icons and the app's name trade places
                            // along the bar, on any edge.
                            Some(SWAP) => {
                                self.save_config(|c| {
                                    norbanner_config::swap_apps_and_name(&mut c.bar.entries);
                                });
                            }
                            // Any program or shortcut (a game's launcher):
                            // it joins the bar's pins, at the end.
                            Some(PIN_SHORTCUT) => {
                                if let Some(path) = crate::picker::program(
                                    owner,
                                    strings::word("pin_shortcut_title"),
                                ) {
                                    self.pin_path(&path);
                                }
                            }
                            _ => {}
                        }
                        self.mark_all_dirty();
                        return;
                    }
                }
            }
        };
        let pinned = self
            .pins
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case(&app_id) || p.owns(&app_id));
        let s = strings::text();
        if from_launcher {
            // The Start menu's menu: Windows' own commands for the app,
            // with ours above them (run as administrator, pin).
            use crate::menu::{Entry, ShellChoice, ShellTarget};
            const RUN_AS_ADMIN: u32 = 4;
            let mut ours = vec![Entry::Item(
                PIN,
                if pinned {
                    s.unpin_from_bar.to_string()
                } else {
                    s.pin_to_bar.to_string()
                },
            )];
            // `runas` works on a file: packaged (Store) apps have none behind
            // their id, so the entry would only fail.
            if can_run_as_admin(&app_id) {
                ours.push(Entry::Item(RUN_AS_ADMIN, s.run_as_admin.to_string()));
            }
            for (id, label) in self.folder_entries(&app_id) {
                ours.push(Entry::Item(id, label));
            }
            let (owner, left, top) = (screen.hwnd, screen.rect.left, screen.rect.top);
            let chosen = crate::menu::show_shell(
                self.menu_ctx(),
                owner,
                left + x,
                top + y,
                &ShellTarget::Item(&app_id),
                &ours,
                false,
            );
            match chosen {
                ShellChoice::Ours(RUN_AS_ADMIN) => self.perform(Action::LaunchAsAdmin(app_id)),
                ShellChoice::Ours(PIN) => self.perform(Action::TogglePin(app_id)),
                ShellChoice::Ours(n) if n >= FOLDER_ITEMS => {
                    self.toggle_in_folder((n - FOLDER_ITEMS) as usize, &app_id);
                }
                _ => {}
            }
            self.mark_all_dirty();
            return;
        }
        let mut items: Vec<crate::menu::Item> = vec![Some((
            PIN,
            if pinned {
                s.unpin_from_bar
            } else {
                s.pin_to_bar
            },
        ))];
        if !windows.is_empty() || !elsewhere.is_empty() {
            items.push(Some((NEW, s.new_window)));
        }
        // To the other monitors, or here from them.
        let here = screen.monitor;
        let others: Vec<(u32, isize, String)> = self
            .state
            .monitors
            .iter()
            .filter(|(monitor, _)| *monitor != here)
            .map(|&(monitor, n)| {
                let label = strings::word("move_to_monitor").replace("{}", &n.to_string());
                (
                    MONITOR_ITEMS + n.min(FOLDER_ITEMS - MONITOR_ITEMS - 1),
                    monitor,
                    label,
                )
            })
            .collect();
        if !windows.is_empty() && !others.is_empty() {
            items.push(None);
            items.extend(
                others
                    .iter()
                    .map(|(id, _, label)| Some((*id, label.as_str()))),
            );
        }
        if !elsewhere.is_empty() {
            items.push(None);
            items.push(Some((BRING, strings::word("bring_here"))));
        }
        if !windows.is_empty() {
            items.push(None);
            items.push(Some((
                CLOSE,
                if windows.len() > 1 {
                    s.close_windows
                } else {
                    s.close_window
                },
            )));
            items.push(Some((END, strings::word("end_task"))));
        }
        let folder_entries = self.folder_entries(&app_id);
        if !folder_entries.is_empty() {
            items.push(None);
            items.extend(
                folder_entries
                    .iter()
                    .map(|(id, label)| Some((*id, label.as_str()))),
            );
        }
        let (owner, left, top) = (screen.hwnd, screen.rect.left, screen.rect.top);
        let chosen = crate::menu::show(self.menu_ctx(), owner, left + x, top + y, &items);
        match chosen {
            Some(PIN) => self.perform(Action::TogglePin(app_id)),
            Some(n) if n >= FOLDER_ITEMS => {
                self.toggle_in_folder((n - FOLDER_ITEMS) as usize, &app_id);
            }
            Some(BRING) => self.perform(Action::MoveWindows {
                windows: elsewhere,
                monitor: here,
            }),
            Some(n) if n >= MONITOR_ITEMS => {
                if let Some(&(_, monitor, _)) = others.iter().find(|(id, _, _)| *id == n) {
                    self.perform(Action::MoveWindows { windows, monitor });
                }
            }
            Some(NEW) => self.perform(Action::Launch(app_id)),
            Some(CLOSE) => shell_launcher::close(&windows),
            Some(END) => self.end_task(&app_id, &windows),
            _ => {}
        }
        self.mark_all_dirty();
    }

    /// Ends an app that does not close, once the user agrees: what was not
    /// saved is lost.
    fn end_task(&mut self, app_id: &str, windows: &[isize]) {
        let title = match self.state.icons.name(app_id) {
            Some(name) => format!("{}: {name}", strings::word("end_task")),
            None => strings::word("end_task").to_string(),
        };
        if !confirm(&title, strings::word("end_task_body")) {
            return;
        }
        if !shell_launcher::end(windows) {
            self.tell(
                crate::modules::notice::Kind::Failed,
                strings::word("end_task_failed"),
                strings::word("end_task_failed_body"),
            );
        }
    }

    /// The menu of an app in the background apps bubble: bring it forward,
    /// show its program in its folder, or close it.
    fn tray_menu(&mut self, i: usize, path: &str, x: i32, y: i32) {
        use crate::menu::Entry;
        let word = crate::strings::word;
        let mut entries = vec![Entry::Icon(1, word("open").into(), crate::icons::APPS)];
        // The app's own tray menu, when its icon reached the shell.
        if crate::tray_host::has_icon(path) {
            entries.push(Entry::Icon(
                4,
                word("app_menu").into(),
                crate::icons::SETTINGS,
            ));
        }
        entries.extend([
            Entry::Icon(2, word("reveal").into(), crate::icons::FOLDER),
            Entry::Separator,
            Entry::Icon(3, strings::text().tray_close.into(), crate::icons::CLOSE),
        ]);
        let screen = &self.screens[i];
        let (owner, left, top) = (screen.hwnd, screen.rect.left, screen.rect.top);
        let chosen = crate::menu::show_entries(self.menu_ctx(), owner, left + x, top + y, &entries);
        match chosen {
            Some(1) => self.perform(Action::OpenTrayApp(path.to_string())),
            Some(2) => norbanner_shell::desktop_items::reveal(std::path::Path::new(path)),
            Some(3) => self.perform(Action::CloseTrayApp(path.to_string())),
            Some(4) => {
                crate::tray_host::click(path, crate::tray_host::Click::Menu);
            }
            _ => {}
        }
        self.mark_all_dirty();
    }

    /// What menus need to draw themselves.
    fn menu_ctx(&self) -> crate::menu::Ctx<'_> {
        crate::menu::Ctx {
            gpu: &self.gpu,
            palette: self.theme.palette,
            glass: crate::ui::glass(&self.config, &self.theme.palette)
                .map(|(_, c)| (self.config.theme.glass_tint, c)),
            moving: crate::ui::desktop_moves(&self.config, &self.state),
        }
    }

    /// Whether the shell is in its dark mode.
    fn is_dark(&self) -> bool {
        match self.config.theme.mode {
            Mode::Dark => true,
            Mode::Light => false,
            Mode::System => !system::uses_light_theme(),
        }
    }

    /// Whether lyrics are looked up for the island, the visible Media page,
    /// or a desktop widget that needs them.
    fn lyrics_wanted(&self) -> bool {
        self.config.dashboard.lyrics || self.desk_wants_lyrics()
    }

    /// The menu of where `song`'s lyrics come from: the services that have
    /// them, and how finely each is timed. `None` until it is looked up.
    fn lyrics_entries(&self, song: &crate::lyrics::Song) -> Option<Vec<crate::menu::Entry>> {
        use crate::menu::Entry;
        let word = crate::strings::word;
        let fetcher = self.lyrics.as_ref()?;
        let (versions, auto) = fetcher.versions(song)?;
        // A chosen service that has nothing now leaves the automatic one.
        let chosen = fetcher
            .chosen(song)
            .filter(|&chosen| versions.iter().any(|v| v.source == chosen));
        let name = |source: usize| crate::lyrics::SOURCES[source].0;
        let mut entries = Vec::new();
        if let Some(auto) = versions.get(auto) {
            entries.push(Entry::Check(
                LYRICS_MENU,
                word("lyrics_auto").replace("{}", name(auto.source)),
                chosen.is_none(),
            ));
            entries.push(Entry::Separator);
        }
        entries.extend(versions.iter().map(|version| {
            let timing = word(if norbanner_core::lyrics::word_timed(&version.lines) {
                "lyrics_by_word"
            } else {
                "lyrics_by_line"
            });
            Entry::Check(
                LYRICS_MENU + 1 + version.source as u32,
                timing.replace("{}", name(version.source)),
                chosen == Some(version.source),
            )
        }));
        if !versions.is_empty() {
            entries.push(Entry::Separator);
        }
        entries.push(Entry::Icon(
            LYRICS_AGAIN,
            word("lyrics_again").into(),
            crate::icons::RESTART_ALT,
        ));
        Some(entries)
    }

    /// Does what was picked in the menu of [`Self::lyrics_entries`].
    fn lyrics_chosen(&mut self, song: &crate::lyrics::Song, id: u32) {
        let Some(fetcher) = &mut self.lyrics else {
            return;
        };
        if id == LYRICS_AGAIN {
            fetcher.again(song, Some(Duration::from_secs(song.seconds)));
        } else {
            let source = id.checked_sub(LYRICS_MENU + 1).map(|n| n as usize);
            if fetcher.chosen(song) != source {
                fetcher.choose(song, source);
                // It corrected the other version's timing.
                self.lyrics_offsets.remove(song);
            }
        }
        self.sync_lyrics();
        self.mark_desks_dirty();
    }

    /// A click on the bare frame goes to the window beside it, as a click
    /// on the screen's edge does without a frame: the close button of a
    /// maximized window is in the corner, the browser's tabs at the top.
    /// `true` when it went on.
    fn click_through_frame(&mut self, i: usize, lx: f32, ly: f32) -> bool {
        let screen = &mut self.screens[i];
        let (w, h) = screen.placements.size;
        let bar = screen.placements.bar_width;
        let on_bar = screen.show_bar
            && match self.config.bar.side {
                Side::Left => lx < bar,
                Side::Right => lx > w - bar,
                Side::Top => ly < bar,
                Side::Bottom => ly > h - bar,
            };
        if on_bar || screen.is_fullscreen || !screen.scene_bare_frame(lx, ly) {
            return false;
        }
        let (tx, ty) = screen.scene_into_hole(lx, ly);
        let s = screen.scale;
        let target = POINT {
            x: screen.rect.left + (tx * s).round() as i32,
            y: screen.rect.top + (ty * s).round() as i32,
        };
        // The shell lets the mouse through there first: until then the
        // point is the shell's own.
        screen.pointer = Some((tx, ty));
        screen.update_transparency(Some((tx, ty)));
        if !belongs_to_an_app(target) {
            screen.pointer = Some((lx, ly));
            screen.update_transparency(Some((lx, ly)));
            return false;
        }
        click_at(target);
        true
    }

    /// The right-click menu of the lyrics island.
    fn lyrics_menu(&mut self, i: usize, x: i32, y: i32) {
        let Some(song) = self.state.media.as_ref().and_then(song_of) else {
            return;
        };
        let Some(entries) = self.lyrics_entries(&song) else {
            return;
        };
        let screen = &self.screens[i];
        let chosen = crate::menu::show_entries(
            self.menu_ctx(),
            screen.hwnd,
            screen.rect.left + x,
            screen.rect.top + y,
            &entries,
        );
        if let Some(id) = chosen {
            self.lyrics_chosen(&song, id);
        }
    }

    /// Brings the lyrics island up to date with the playing song: looks the
    /// song up if needed, picks the line and word being sung, and sets a
    /// one-shot timer for the next change. Nothing runs in between.
    fn sync_lyrics(&mut self) {
        let now = Instant::now();
        let track = self.state.media.as_ref().filter(|_| self.lyrics_wanted());
        // Only once the player has said how long the song is: without it
        // another recording's timings could be taken (and kept).
        let song = track.and_then(song_of);
        // `None` while not known yet (looking, or the last look failed);
        // `Some(None)` when the song has no synced lyrics.
        let looked = match (&mut self.lyrics, track, &song) {
            (Some(fetcher), Some(track), Some(song)) => {
                fetcher.get(song, track.timeline.map(|timeline| timeline.duration))
            }
            _ => None,
        };
        let waiting = track.is_some() && self.lyrics.is_some() && looked.is_none();
        let lines = looked.flatten();
        let timeline = track.and_then(|track| track.timeline);
        let (Some(lines), Some(song)) = (lines, song) else {
            // SAFETY: Re-arms or stops our own timer.
            unsafe {
                if waiting {
                    // Ask again in a moment: a busy worker, a failed look
                    // (no network yet, the service slow) or a length still
                    // to come all clear up on their own.
                    SetTimer(Some(self.control), TIMER_LYRICS, 5000, None);
                } else {
                    let _ = KillTimer(Some(self.control), TIMER_LYRICS);
                }
            }
            if self.state.lyrics.take().is_some() {
                self.mark_all_dirty();
            }
            return;
        };
        let offset_ms = self.lyrics_offsets.get(&song).copied().unwrap_or(0);
        let position = timeline.map(|timeline| {
            let at = timeline.position_at(now) + LYRICS_LEAD;
            if offset_ms >= 0 {
                at + Duration::from_millis(offset_ms.unsigned_abs().into())
            } else {
                at.saturating_sub(Duration::from_millis(offset_ms.unsigned_abs().into()))
            }
        });
        let current =
            position.and_then(|position| norbanner_core::lyrics::index_at(&lines, position));
        // Whole-line animations need no word steps (and no wake-ups for them).
        let by_word =
            crate::modules::lyrics::Mode::from(&self.config.dashboard.lyrics_animation).by_word();
        let words = current
            .zip(position)
            .filter(|_| by_word)
            .map_or(0, |(i, position)| {
                norbanner_core::lyrics::words_at(&lines[i], position)
            });
        let mut dirty = false;
        match &mut self.state.lyrics {
            Some(view) if Arc::ptr_eq(&view.lines, &lines) => {
                if view.current != current {
                    view.previous = view.current;
                    view.current = current;
                    view.changed = now;
                    view.previous_words = 0;
                    view.words = words;
                    view.word_changed = now;
                    dirty = true;
                } else if view.words != words {
                    view.previous_words = view.words;
                    view.words = words;
                    view.word_changed = now;
                    dirty = true;
                }
                if view.offset_ms != offset_ms {
                    view.offset_ms = offset_ms;
                    view.offset_changed = Some(now);
                    dirty = true;
                }
            }
            _ => {
                self.state.lyrics = Some(LyricsView {
                    lines: lines.clone(),
                    current,
                    previous: None,
                    changed: now,
                    words,
                    previous_words: 0,
                    word_changed: now,
                    offset_ms,
                    offset_changed: None,
                });
                dirty = true;
            }
        }
        if dirty {
            self.mark_all_dirty();
        }
        let next = timeline
            .filter(|timeline| timeline.advancing(now))
            .zip(position)
            .and_then(|(_, position)| {
                let next = if by_word {
                    norbanner_core::lyrics::next_change(&lines, position)
                } else {
                    lines
                        .get(lines.partition_point(|line| line.at <= position))
                        .map(|line| line.at)
                };
                next.map(|next| next.saturating_sub(position))
            });
        // SAFETY: (Re)arms or stops a timer on our own window.
        unsafe {
            match next {
                Some(wait) => {
                    let ms = wait.as_millis().clamp(16, 60_000) as u32;
                    SetTimer(Some(self.control), TIMER_LYRICS, ms, None);
                }
                None => {
                    let _ = KillTimer(Some(self.control), TIMER_LYRICS);
                }
            }
        }
    }

    /// The screen under the pointer, else the first.
    fn pointer_screen(&self) -> Option<usize> {
        let mut point = POINT::default();
        // SAFETY: Out-pointer is a valid local.
        if unsafe { GetCursorPos(&mut point) }.is_ok()
            && let Some(i) = self.screens.iter().position(|s| {
                point.x >= s.rect.left
                    && point.x < s.rect.right
                    && point.y >= s.rect.top
                    && point.y < s.rect.bottom
            })
        {
            return Some(i);
        }
        (!self.screens.is_empty()).then_some(0)
    }

    fn screen_index(&self, hwnd: isize) -> Option<usize> {
        self.screens.iter().position(|s| s.id() == hwnd)
    }

    // ---- drawers -------------------------------------------------------

    fn open_keyboard_drawer(&mut self, index: usize, launcher: bool) {
        self.close_keyboard_languages();
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        for (i, screen) in self.screens.iter_mut().enumerate() {
            if i != index {
                screen.launcher.set(false, scale, now);
                screen.session.set(false, scale, now);
                screen.battery.set(false, scale, now);
                screen
                    .dash_state
                    .select(crate::modules::dashboard::Page::Dashboard, now);
                screen.set_activatable(false);
            }
        }
        let screen = &mut self.screens[index];
        if launcher {
            screen.session.set(false, scale, now);
            screen.battery.set(false, scale, now);
            screen
                .dash_state
                .select(crate::modules::dashboard::Page::Dashboard, now);
            // The dashboard hangs from the top; on short screens the two
            // would meet in the middle, so only one shows.
            screen.dashboard.set(false, scale, now);
            screen.dashboard_pinned = false;
            screen.launcher.set(true, scale, now);
            self.launcher.clear();
            self.launcher.refresh(&self.state.apps, &self.config);
            for item in
                self.launcher.items.iter().take(
                    crate::modules::launcher::GRID_COLUMNS * crate::modules::launcher::GRID_ROWS,
                )
            {
                if let crate::modules::launcher::Kind::App(id) = &item.kind {
                    let _ = self.state.icons.get(id);
                }
            }
        } else {
            screen.launcher.set(false, scale, now);
            // The other panels on that side make way for it.
            screen.wifi.set(false, scale, now);
            screen.bluetooth.set(false, scale, now);
            screen.battery.set(false, scale, now);
            screen.mixer.set(false, scale, now);
            screen.session.set(true, scale, now);
            screen.session_pinned = true;
            self.session.focused = None;
        }
        screen.set_activatable(true);
        screen.dirty = true;
        let hwnd = screen.hwnd;
        let id = screen.id();
        let front = tracker::foreground_window();
        if !self.screens.iter().any(|s| s.id() == front) {
            self.previous_front = front;
        }
        self.keyboard = Some(id);
        take_focus(hwnd);
    }

    fn close_keyboard_drawers(&mut self) {
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        self.close_keyboard_languages();
        // The Wi-Fi panel forgets what was typed in it.
        self.state.wifi.password.clear();
        self.state.wifi.selected = None;
        self.state.wifi.reveal = false;
        self.state.bt_panel.selected = None;
        self.state.bt_panel.problem = None;
        for screen in &mut self.screens {
            screen.launcher.set(false, scale, now);
            screen.session.set(false, scale, now);
            screen.session_pinned = false;
            screen.wifi.set(false, scale, now);
            screen.bluetooth.set(false, scale, now);
            screen.battery.set(false, scale, now);
            screen
                .dash_state
                .select(crate::modules::dashboard::Page::Dashboard, now);
            screen.set_activatable(false);
            screen.dirty = true;
        }
        self.keyboard = None;
    }

    fn close_battery(&mut self) {
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        for screen in &mut self.screens {
            if screen.battery.wanted {
                screen.battery.set(false, scale, now);
                screen.set_activatable(false);
                screen.dirty = true;
            }
        }
        self.keyboard = None;
    }

    /// Opens the Wi-Fi panel on the pointer's screen (it takes the keyboard,
    /// for passwords), or closes it.
    fn toggle_wifi(&mut self) {
        if self.screens.iter().any(|s| s.wifi.wanted) {
            self.close_keyboard_drawers();
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        let before = self.leave_control_centre(i);
        let (scale, now) = (self.config.appearance.anim(), Instant::now());
        self.state.wifi.problem = None;
        self.state.wifi.asks_password = false;
        let screen = &mut self.screens[i];
        screen.wifi.set(true, scale, now);
        screen.wifi.open_from(before, scale, now);
        screen.set_activatable(true);
        screen.dirty = true;
        let (hwnd, id) = (screen.hwnd, screen.id());
        let front = tracker::foreground_window();
        if !self.screens.iter().any(|s| s.id() == front) {
            self.previous_front = front;
        }
        self.keyboard = Some(id);
        take_focus(hwnd);
        self.wifi_work(|| None);
    }

    /// Gives the keyboard back to the app a panel of the shell took it from.
    fn return_focus(&mut self) {
        let front = tracker::foreground_window();
        let app = HWND(self.previous_front as *mut _);
        // SAFETY: A read-only query; a window that is gone reads as false.
        let minimized = unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(app) }.as_bool();
        if !minimized && !app.is_invalid() && self.screens.iter().any(|s| s.id() == front) {
            shell_launcher::activate(&[self.previous_front]);
        }
    }

    fn update_language_key(&self) {
        hotkeys::set_language_key(
            self.config.keyboard_switcher() && self.state.keyboard.layouts.len() > 1,
        );
    }

    /// The layouts installed and the one the window in front uses.
    fn refresh_keyboard(&mut self) {
        use norbanner_shell::keyboard;
        let installed = keyboard::installed();
        let known = self.state.keyboard.layouts.iter().map(|l| l.handle);
        let mut changed = !known.eq(installed);
        if changed {
            self.state.keyboard.layouts = keyboard::layouts(strings::word("keyboard_title"));
            self.update_language_key();
        }
        // One just asked for shows at once; the app takes it a moment later.
        // Console windows do not tell theirs (zero).
        if self.language_asked.is_none()
            && let Some(layout) = keyboard::Context::current().map(|c| c.layout)
            && layout != 0
            && let layout = self.state.keyboard.installed(layout)
            && layout != self.state.keyboard.current
        {
            self.state.keyboard.current = layout;
            changed = true;
        }
        let keyboard = &self.state.keyboard;
        self.launcher.layout = keyboard.current;
        if changed {
            self.launcher.layouts = keyboard
                .layouts
                .iter()
                .map(|l| (l.handle, l.name.clone()))
                .collect();
            self.mark_all_dirty();
        }
    }

    /// Opens the keyboard languages on the pointer's screen, or closes them.
    /// They never take the focus: the window in front is the one that
    /// changes language.
    fn toggle_keyboard(&mut self) {
        if self.screens.iter().any(|s| s.keyboard.wanted) {
            self.close_keyboard_languages();
            return;
        }
        self.close_keyboard_drawers();
        self.return_focus();
        self.refresh_keyboard();
        self.show_keyboard_languages(KEYBOARD_SHOWN);
    }

    /// Shows the languages for `time`, and on while the pointer is there.
    fn show_keyboard_languages(&mut self, time: Duration) {
        let Some(i) = self.pointer_screen() else {
            return;
        };
        let (scale, now) = (self.config.appearance.anim(), Instant::now());
        for (n, screen) in self.screens.iter_mut().enumerate() {
            // Not over a panel of the same side; the bar's letters tell.
            let busy = screen.wifi.wanted
                || screen.bluetooth.wanted
                || screen.battery.wanted
                || screen.session_pinned;
            let show = n == i && !screen.is_fullscreen && !busy;
            screen.keyboard.set(show, scale, now);
            screen.keyboard_until = show.then_some(now + time);
            screen.dirty = true;
        }
        self.keyboard_timer(time);
    }

    fn close_keyboard_languages(&mut self) {
        let (scale, now) = (self.config.appearance.anim(), Instant::now());
        for screen in &mut self.screens {
            if screen.keyboard.wanted {
                screen.keyboard.set(false, scale, now);
                screen.keyboard_until = None;
                screen.dirty = true;
            }
        }
    }

    fn keyboard_timer(&self, time: Duration) {
        // SAFETY: One-shot timer on our window.
        unsafe {
            SetTimer(
                Some(self.control),
                TIMER_KEYBOARD,
                time.as_millis() as u32 + 20,
                None,
            );
        }
    }

    /// Asks the window in front to type with the installed layout `layout`.
    fn set_keyboard(&mut self, layout: isize) {
        let Some(context) = norbanner_shell::keyboard::Context::current() else {
            return;
        };
        // Programs running as administrator refuse: the timer sees it.
        let _ = context.request(layout);
        self.language_asked = Some((context, layout));
        self.state.keyboard.current = layout;
        self.mark_all_dirty();
        // SAFETY: One-shot timer on our window.
        unsafe {
            SetTimer(Some(self.control), TIMER_LANGUAGE, 180, None);
        }
    }

    /// A moment after asking: a window that did not change language gets it
    /// through the session, from the shell's own window, and the focus back.
    fn check_language(&mut self) {
        let Some((context, layout)) = self.language_asked.take() else {
            return;
        };
        let now = context.layout_now();
        let front = tracker::foreground_window();
        if self.state.keyboard.installed(now) != layout
            && now != 0
            && front == context.window()
            && let Some(i) = self.pointer_screen()
        {
            self.screens[i].set_activatable(true);
            take_focus(self.screens[i].hwnd);
            if let Err(error) = norbanner_shell::keyboard::activate_session(layout) {
                norbanner_shell::log::line(&format!("keyboard language: {error}"));
            }
            shell_launcher::activate(&[front]);
            self.screens[i].set_activatable(false);
        }
        self.refresh_keyboard();
    }

    /// Windows' Start menu came up although the Windows key opens the
    /// launcher: with a program running as administrator in front (Task
    /// Manager, an installer) Windows keeps the keys from the shell. The
    /// launcher takes its place; Start closes as it loses the focus.
    fn replace_start_menu(&mut self) {
        // SAFETY: One-shot timer on our window.
        unsafe {
            let _ = KillTimer(Some(self.control), TIMER_START);
        }
        if self.start_replaced.is_some() {
            self.hold_launcher_focus();
            return;
        }
        if self.start_checks == 0 || !windows_panel_in_front() {
            self.start_checks = 0;
            return;
        }
        if !start_menu_open() {
            self.start_checks -= 1;
            // SAFETY: As above.
            unsafe {
                SetTimer(Some(self.control), TIMER_START, 40, None);
            }
            return;
        }
        self.start_checks = 0;
        let Some(i) = self.pointer_screen() else {
            return;
        };
        shell_launcher::claim_input();
        self.start_replaced = Some(Instant::now());
        self.open_keyboard_drawer(i, true);
        self.previous_front = self.last_app;
        self.hold_launcher_focus();
    }

    /// Keeps the keyboard in the launcher while Start closes.
    fn hold_launcher_focus(&mut self) {
        let Some(at) = self.start_replaced else {
            return;
        };
        let launcher = self.screens.iter().find(|s| s.launcher.wanted);
        let Some(hwnd) = launcher
            .map(|s| s.hwnd)
            .filter(|_| at.elapsed() < START_GRACE)
        else {
            self.start_replaced = None;
            return;
        };
        if tracker::foreground_window() != hwnd.0 as isize {
            // Start is still there: Esc closes it.
            if at.elapsed() > Duration::from_millis(150) && windows_panel_in_front() {
                shell_launcher::press_escape();
            }
            shell_launcher::claim_input();
            take_focus(hwnd);
        }
        // SAFETY: One-shot timer on our window.
        unsafe {
            SetTimer(Some(self.control), TIMER_START, 40, None);
        }
    }

    /// Opens the battery panel on the pointer's screen, or closes it.
    fn toggle_battery(&mut self) {
        if self.state.battery.is_none() {
            return;
        }
        if self.screens.iter().any(|s| s.battery.wanted) {
            self.close_keyboard_drawers();
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        // It opens where the control centre was: never both, not even while
        // one closes.
        let before = self.leave_control_centre(i);
        let (scale, now) = (self.config.appearance.anim(), Instant::now());
        let screen = &mut self.screens[i];
        screen.battery.set(true, scale, now);
        screen.battery.open_from(before, scale, now);
        screen.set_activatable(true);
        screen.dirty = true;
        let (hwnd, id) = (screen.hwnd, screen.id());
        let front = tracker::foreground_window();
        if !self.screens.iter().any(|s| s.id() == front) {
            self.previous_front = front;
        }
        self.keyboard = Some(id);
        take_focus(hwnd);
    }

    /// Opens the Bluetooth panel on the pointer's screen (it takes the
    /// keyboard, for Esc), or closes it. Opening looks for devices nearby.
    fn toggle_bluetooth(&mut self) {
        if self.screens.iter().any(|s| s.bluetooth.wanted) {
            self.close_keyboard_drawers();
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        let before = self.leave_control_centre(i);
        let (scale, now) = (self.config.appearance.anim(), Instant::now());
        let screen = &mut self.screens[i];
        screen.bluetooth.set(true, scale, now);
        screen.bluetooth.open_from(before, scale, now);
        screen.set_activatable(true);
        screen.dirty = true;
        let (hwnd, id) = (screen.hwnd, screen.id());
        let front = tracker::foreground_window();
        if !self.screens.iter().any(|s| s.id() == front) {
            self.previous_front = front;
        }
        self.keyboard = Some(id);
        take_focus(hwnd);
        self.bluetooth_work(|| None, true);
    }

    /// Runs `job` (a Bluetooth change), then a quick look at the paired
    /// devices, and with `search` a search nearby; off the UI thread.
    fn bluetooth_work(
        &mut self,
        job: impl FnOnce() -> Option<Work> + Send + 'static,
        search: bool,
    ) {
        self.bluetooth_looked = Some(Instant::now());
        if search {
            self.state.bt_panel.searching = true;
        }
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new()
            .name("bluetooth".into())
            .spawn(move || {
                // SAFETY: COM for this worker thread only.
                let _ = unsafe {
                    CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED)
                };
                let post = || {
                    // SAFETY: As in `start_workers`.
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            Some(HWND(control as *mut _)),
                            WM_WORKER,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                };
                if let Some(work) = job() {
                    let _ = tx.send(work);
                    post();
                }
                let _ = tx.send(Work::Bluetooth(
                    norbanner_shell::bluetooth::look(None),
                    false,
                ));
                post();
                if search {
                    let found = norbanner_shell::bluetooth::look(Some(Duration::from_secs(8)));
                    let _ = tx.send(Work::Bluetooth(found, true));
                    post();
                }
            });
    }

    /// Runs `job` (a Wi-Fi change) and then a scan, off the UI thread.
    fn wifi_work(&mut self, job: impl FnOnce() -> Option<Work> + Send + 'static) {
        self.state.wifi.scanning = true;
        self.wifi_scanned = Some(Instant::now());
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let _ = thread::Builder::new().name("wifi".into()).spawn(move || {
            // SAFETY: COM for this worker thread only.
            let _ =
                unsafe { CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
            let post = || {
                // SAFETY: As in `start_workers`.
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(HWND(control as *mut _)),
                        WM_WORKER,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            };
            if let Some(work) = job() {
                let _ = tx.send(work);
                post();
            }
            let _ = tx.send(Work::Wifi(norbanner_shell::wifi::scan()));
            post();
        });
    }

    fn weather_work(&mut self) {
        if self.state.weather.loading {
            return;
        }
        self.state.weather.loading = true;
        self.state.weather.error = None;
        let tx = self.work_tx.clone();
        let control = self.control.0 as isize;
        let location = self.config.services.weather_location.clone();
        let _ = thread::Builder::new()
            .name("weather".into())
            .spawn(move || {
                let result = crate::weather::fetch(&location);
                let _ = tx.send(Work::Weather(result));
                wake(control);
            });
    }

    /// Joins the open row's network, with the typed password if it asks
    /// for one (handed to Windows and dropped here).
    fn wifi_connect(&mut self) {
        let view = &mut self.state.wifi;
        let Some(ssid) = view.selected.clone() else {
            return;
        };
        let connected = view
            .report
            .as_ref()
            .is_some_and(|r| r.networks.iter().any(|n| n.ssid == ssid && n.connected));
        if view.joining.is_some() || connected {
            return;
        }
        let password = if view.asks_password {
            if view.password.is_empty() {
                return;
            }
            Some(std::mem::take(&mut view.password))
        } else {
            None
        };
        view.joining = Some(ssid.clone());
        view.problem = None;
        view.reveal = false;
        self.mark_all_dirty();
        self.wifi_work(move || {
            let outcome = norbanner_shell::wifi::connect(&ssid, password.as_deref());
            Some(Work::WifiJoined(ssid, outcome))
        });
    }

    /// A key while the Wi-Fi panel is open; `false` if it is not its.
    fn wifi_key(
        &mut self,
        vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY,
        ctrl: bool,
    ) -> bool {
        match vk {
            VK_ESCAPE => {
                if self.state.wifi.selected.is_some() {
                    self.state.wifi.selected = None;
                    self.state.wifi.password.clear();
                } else {
                    self.close_keyboard_drawers();
                }
            }
            VK_RETURN => self.wifi_connect(),
            VK_BACK => {
                if ctrl {
                    self.state.wifi.password.clear();
                } else {
                    self.state.wifi.password.pop();
                }
            }
            _ if ctrl && vk.0 == u16::from(b'V') => {
                let typing = self.state.wifi.asks_password && self.state.wifi.selected.is_some();
                if typing && let Some(text) = clipboard_text(self.control) {
                    let text: String = text.chars().filter(|c| !c.is_control()).collect();
                    self.state.wifi.password.push_str(&text);
                }
            }
            _ => return false,
        }
        self.mark_all_dirty();
        true
    }

    fn toggle_launcher(&mut self) {
        if !self.config.launcher.enabled {
            return;
        }
        let open = self.screens.iter().any(|s| s.launcher.wanted);
        if open {
            self.close_keyboard_drawers();
            self.return_focus();
        } else if let Some(i) = self.pointer_screen() {
            self.open_keyboard_drawer(i, true);
        }
    }

    /// What the control centre shows of the Wi-Fi, looked at as it opens
    /// unless it is recent.
    fn control_centre_opened(&mut self) {
        if !self.state.wifi.scanning
            && self.state.wifi.joining.is_none()
            && self
                .wifi_scanned
                .is_none_or(|at| at.elapsed() > Duration::from_secs(30))
        {
            self.wifi_work(|| None);
        }
    }

    /// Closes every panel, for another to open on screen `index`. One asked
    /// for from the control centre comes out of the same place: it takes
    /// over at once and goes on from where that was, which is returned.
    fn leave_control_centre(&mut self, index: usize) -> f32 {
        let now = Instant::now();
        let before = self.screens[index].session.progress(now).clamp(0.0, 1.0);
        self.close_keyboard_drawers();
        self.screens[index].session.close_now();
        before
    }

    /// The timer, once a second: what is left of it, or its end.
    fn timer_tick(&mut self, now: Instant) {
        if let Some(timer) = self.state.timer {
            if now >= timer.ends {
                self.state.timer = None;
                self.state.timer_done = Some((now, timer.total.as_secs().div_ceil(60)));
                norbanner_shell::sound::alarm();
                self.mark_all_dirty();
            }
            for screen in &mut self.screens {
                screen.dirty |= screen.session.wanted;
            }
        }
        if let Some((at, _)) = self.state.timer_done
            && now.duration_since(at) > Duration::from_secs(60)
        {
            self.state.timer_done = None;
            self.mark_all_dirty();
        }
    }

    fn toggle_session(&mut self) {
        if !self.config.session.enabled {
            return;
        }
        // Opened by the pointer over the power button: the click keeps it.
        let pinned = self
            .screens
            .iter()
            .any(|s| s.session.wanted && s.session_pinned);
        if pinned {
            self.close_keyboard_drawers();
            for screen in &mut self.screens {
                screen.session_dismissed = true;
            }
        } else if let Some(i) = self.pointer_screen() {
            self.open_keyboard_drawer(i, false);
            self.control_centre_opened();
        }
    }

    fn toggle_dashboard(&mut self) {
        if !self.config.dashboard.enabled {
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        let screen = &mut self.screens[i];
        let open = !screen.dashboard.wanted;
        let launcher_open = screen.launcher.wanted;
        screen.dashboard.set(open, scale, now);
        screen.dashboard_pinned = open;
        screen.dirty = true;
        if open {
            if screen.dash_state.page == crate::modules::dashboard::Page::Dashboard {
                self.state.usage = self.sampler.sample();
            }
            // Never both: asking for the dashboard puts the launcher away.
            if launcher_open {
                self.close_keyboard_drawers();
            }
        } else {
            screen
                .dash_state
                .select(crate::modules::dashboard::Page::Dashboard, now);
        }
        self.keep_spectrum();
        self.sync_lyrics();
        if open && self.weather_stale() {
            self.weather_work();
        }
    }

    /// The bar's weather item: the dashboard opens (and stays, as after a
    /// click) on its weather page; a second click closes it again.
    fn open_weather(&mut self) {
        if !self.config.dashboard.enabled {
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        let now = Instant::now();
        let scale = self.config.appearance.anim();
        {
            let screen = &mut self.screens[i];
            if screen.dashboard.wanted
                && screen.dash_state.page == crate::modules::dashboard::Page::Weather
            {
                screen.dashboard.set(false, scale, now);
                screen.dashboard_pinned = false;
                screen
                    .dash_state
                    .select(crate::modules::dashboard::Page::Dashboard, now);
                screen.dirty = true;
                return;
            }
        }
        // Never both: the dashboard asks the launcher to make way (which
        // also puts the weather page away, so this comes first).
        if self.screens[i].launcher.wanted {
            self.close_keyboard_drawers();
        }
        let screen = &mut self.screens[i];
        screen
            .dash_state
            .select(crate::modules::dashboard::Page::Weather, now);
        screen.dashboard.set(true, scale, now);
        screen.dashboard_pinned = true;
        screen.dirty = true;
        if self.weather_stale() {
            self.weather_work();
        }
    }

    /// Whether the weather should be looked up again: never looked up, or
    /// the last look is old (sooner after a failure).
    fn weather_stale(&self) -> bool {
        let view = &self.state.weather;
        if view.loading {
            return false;
        }
        let wait = if view.error.is_some() { 120 } else { 30 * 60 };
        view.fetched
            .is_none_or(|at| at.elapsed() > Duration::from_secs(wait))
    }

    /// Whether the bar shows the weather, so it is kept up to date without
    /// the dashboard being open.
    fn bar_shows_weather(&self) -> bool {
        self.config
            .bar
            .entries
            .iter()
            .any(|e| e.enabled && e.id == "weather")
    }

    /// Settings found a newer version (and the user installs by hand): it
    /// is remembered as pending, and its bubble comes out unless the user
    /// put it off a moment ago.
    fn update_available(&mut self, version: &str) {
        let version = version.trim_start_matches('v');
        if !self.config.general.check_updates || !newer(version, env!("CARGO_PKG_VERSION")) {
            return;
        }
        if self.update_check.pending.as_deref() != Some(version) {
            self.update_check.pending = Some(version.to_string());
            self.update_check.snoozed = None;
            self.update_check
                .save(&update_check_path(&self.config_path));
        }
        self.remind_update();
    }

    /// Wallpaper Engine started (`folder`: its folder) or closed. While it
    /// runs its wallpaper has priority: Norbanner's desktop stops drawing
    /// its own over it, so the moving wallpaper shows, and the shell's
    /// colours follow it (its config file is watched). Once it closes,
    /// Norbanner's wallpaper comes back.
    fn engine_changed(&mut self, folder: Option<PathBuf>) {
        self.state.engine = folder.is_some();
        self.engine_wallpaper = None;
        self.wallpaper_stamp = None;
        self.engine_watch = folder.and_then(|folder| {
            FileWatch::new(&folder, self.control.0 as isize, WM_ENGINE_WALLPAPER)
        });
        self.wallpaper_forced = true;
        // SAFETY: One-shot timer on our window: the colours are read again.
        unsafe {
            SetTimer(Some(self.control), TIMER_WALLPAPER, 400, None);
        }
        self.mark_desks_dirty();
        self.mark_all_dirty();
    }

    /// At start: a pending version that is now the running one was just
    /// installed, and the bubble says so; one still waiting comes back.
    fn resume_update(&mut self) {
        let current = env!("CARGO_PKG_VERSION");
        if let Some(pending) = self.update_check.pending.clone()
            && !newer(&pending, current)
        {
            self.update_check.pending = None;
            self.update_check.snoozed = None;
            self.update_check
                .save(&update_check_path(&self.config_path));
            if pending == current {
                self.state.update = Some(pending);
                self.state.update_status = crate::modules::update::UpdateStatus::Done;
                self.update_done = Some(Instant::now());
            }
        }
        self.remind_update();
    }

    /// Brings the bubble of the pending update back once "Later" is over.
    fn remind_update(&mut self) {
        if self.state.update.is_some() || !self.config.general.check_updates {
            return;
        }
        let Some(pending) = self.update_check.pending.clone() else {
            return;
        };
        if self
            .update_check
            .snoozed
            .is_some_and(|until| SystemTime::now() < until)
            || !newer(&pending, env!("CARGO_PKG_VERSION"))
        {
            return;
        }
        self.state.update = Some(pending);
        self.state.update_status = crate::modules::update::UpdateStatus::Offered;
        self.mark_all_dirty();
    }

    /// Once a day, while the user is away, starts Settings in the
    /// background: it looks for a newer version, then installs it or tells
    /// the shell (Settings → automatic updates). The shell itself never
    /// touches the network.
    fn maybe_check_for_update(&mut self) {
        if !self.config.general.check_updates
            || self.state.update.is_some()
            || !self.update_check.due(SystemTime::now())
            || idle_for() < UPDATE_IDLE
        {
            return;
        }
        let Some(settings) = settings_exe() else {
            return;
        };
        // Recorded first: a failing start is not retried every minute.
        self.update_check.last = Some(SystemTime::now());
        self.update_check
            .save(&update_check_path(&self.config_path));
        if let Err(error) = std::process::Command::new(&settings)
            .arg("--update")
            .spawn()
        {
            norbanner_shell::log::line(&format!("could not look for updates: {error}"));
        }
    }

    fn show_osd(&mut self) {
        // The control centre has the same sliders.
        if !self.config.osd.enabled || self.screens.iter().any(|s| s.session.wanted) {
            return;
        }
        let Some(i) = self.pointer_screen() else {
            return;
        };
        let now = Instant::now();
        let delay = Duration::from_millis(u64::from(self.config.osd.hide_delay));
        let screen = &mut self.screens[i];
        screen.osd_state.until = Some(now + delay);
        screen.osd.set(true, self.config.appearance.anim(), now);
        screen.dirty = true;
        // SAFETY: One-shot timer on our window (re-armed on every change).
        unsafe {
            SetTimer(
                Some(self.control),
                TIMER_OSD,
                self.config.osd.hide_delay + 20,
                None,
            );
        }
    }

    // ---- actions -------------------------------------------------------

    /// A session action from the control centre, the launcher or IPC. Shut
    /// down and restart ask first when `session.confirm_power` is on; once
    /// confirmed (or when they do not ask) they run as they always did.
    fn session_action(&mut self, action: shell_session::Action) {
        // A request already waiting for its answer is not asked again, and no
        // other session action runs behind the question.
        if self.state.confirm_power.is_some() {
            return;
        }
        self.perform(Action::CloseDrawers);
        if self.config.session.confirm_power
            && crate::modules::confirm::needs_confirmation(action)
            && self.after_overlay.is_none()
        {
            self.state.confirm_power = Some(crate::modules::confirm::Confirm::new(action));
            self.focus_confirm();
            self.mark_all_dirty();
            return;
        }
        self.run_session(action);
    }

    /// Gives the keyboard to the main screen (where the power confirmation's
    /// card shows) so Esc and Enter reach it even when the control centre was
    /// only hovered open; without a primary flag, the pointer's screen.
    fn focus_confirm(&mut self) {
        let Some(i) = self
            .screens
            .iter()
            .position(|s| s.primary)
            .or_else(|| self.pointer_screen())
        else {
            return;
        };
        let front = tracker::foreground_window();
        if !self.screens.iter().any(|s| s.id() == front) {
            self.previous_front = front;
        }
        let screen = &mut self.screens[i];
        screen.set_activatable(true);
        let (hwnd, id) = (screen.hwnd, screen.id());
        self.keyboard = Some(id);
        take_focus(hwnd);
    }

    /// Lets the keyboard go back to the app it came from when the
    /// confirmation closes.
    fn release_confirm_focus(&mut self) {
        for screen in &mut self.screens {
            screen.set_activatable(false);
        }
        self.keyboard = None;
        self.return_focus();
    }

    /// Does a session action now: its Game Over screen first when the
    /// shutdown animation is on, then Windows' own action.
    fn run_session(&mut self, action: shell_session::Action) {
        use crate::modules::overlay::{Farewell, Overlay};
        let farewell = match action {
            shell_session::Action::Shutdown => Some(Farewell::Shutdown),
            shell_session::Action::Reboot => Some(Farewell::Restart),
            shell_session::Action::Logout => Some(Farewell::Logout),
            shell_session::Action::Sleep | shell_session::Action::Hibernate => {
                Some(Farewell::Sleep)
            }
            shell_session::Action::Lock => None,
        };
        if let Some(farewell) = farewell
            && self.config.appearance.shutdown_animation
            && self.after_overlay.is_none()
        {
            self.after_overlay = Some(action);
            self.state.overlay = Some(Overlay::Bye(Instant::now(), farewell));
            self.mark_all_dirty();
            return;
        }
        if let Err(error) = shell_session::run_with_window(action, self.control) {
            norbanner_shell::log::line(&format!("session action failed: {error}"));
        }
    }

    pub fn perform(&mut self, action: Action) {
        let now = Instant::now();
        // While the power confirmation shows, only its own answers act: clicks
        // and shortcuts must not reach the UI behind it.
        if self.state.confirm_power.is_some()
            && !matches!(
                action,
                Action::ConfirmPower
                    | Action::CancelPower
                    | Action::IgnoreClick
                    | Action::Session(_)
            )
        {
            return;
        }
        match action {
            Action::ToggleLauncher => self.toggle_launcher(),
            Action::ToggleSession => self.toggle_session(),
            Action::ToggleDashboard => self.toggle_dashboard(),
            Action::DashboardPage(page) => {
                let Some(i) = self.pointer_screen() else {
                    return;
                };
                let now = Instant::now();
                let visible = self.screens[i].dashboard.wanted;
                self.screens[i].dash_state.select(page, now);
                if visible && matches!(page, crate::modules::dashboard::Page::Dashboard) {
                    self.state.usage = self.sampler.sample();
                }
                self.screens[i].dirty = true;
                if visible {
                    self.keep_spectrum();
                    self.sync_lyrics();
                }
                if visible
                    && page == crate::modules::dashboard::Page::Weather
                    && self.weather_stale()
                {
                    self.weather_work();
                }
            }
            Action::OpenWeather => self.open_weather(),
            Action::RefreshWeather => self.weather_work(),
            Action::CloseDrawers => {
                self.close_keyboard_drawers();
                let scale = self.config.appearance.anim();
                for screen in &mut self.screens {
                    screen.dashboard.set(false, scale, now);
                    screen.dashboard_pinned = false;
                    screen.osd.set(false, scale, now);
                }
            }
            Action::Launch(id) | Action::LauncherApp(id) => {
                self.launcher.record(&id);
                self.close_keyboard_drawers();
                shell_launcher::open_detached(&id);
            }
            Action::LaunchAsAdmin(id) => {
                self.launcher.record(&id);
                self.close_keyboard_drawers();
                shell_launcher::open_as_admin_detached(&id);
            }
            Action::LauncherRun(index) => match self.launcher.run(index, &self.config) {
                Some(action) => {
                    // Commands that show their result in the launcher keep
                    // it open (the look, the wallpaper gallery); the rest
                    // close it first, so what they open isn't behind it.
                    let stays = matches!(
                        action,
                        Action::SetVariant(_)
                            | Action::SetMode(_)
                            | Action::ToggleNeon
                            | Action::ToggleLiquidGlass
                            | Action::ToggleDesktopIcons
                            | Action::NextWallpaper
                            | Action::StopLiveWallpaper
                            | Action::SetWallpaper(_)
                    );
                    if !stays && !matches!(action, Action::CopyText(_) | Action::Launch(_)) {
                        self.close_keyboard_drawers();
                        // The window that was in front is the one that
                        // changes language.
                        if matches!(action, Action::SetKeyboard(_)) {
                            self.return_focus();
                        }
                    }
                    self.perform(action);
                    if stays && !self.launcher.in_gallery() {
                        // "Turn on" becomes "turn off".
                        self.refresh_launcher();
                    }
                }
                None => self.refresh_launcher(),
            },
            Action::LauncherListScroll(delta) => {
                self.launcher.scroll_list(delta * 3);
                self.request_visible_icons();
                self.mark_all_dirty();
            }
            Action::LauncherView(view) => {
                self.launcher.show(view);
                self.request_visible_icons();
                self.mark_all_dirty();
            }
            Action::Screenshot => {
                self.close_keyboard_drawers();
                // After the launcher has slid away, or it would be in the
                // picture.
                let _ = thread::Builder::new().name("screenshot".into()).spawn(|| {
                    thread::sleep(Duration::from_millis(320));
                    open_uri("ms-screenclip:");
                });
            }
            Action::ClipboardHistory | Action::EmojiPanel => {
                self.close_keyboard_drawers();
                // Give the keyboard back to the app in front, then open the
                // panel for it.
                let front = self.previous_front;
                if front != 0 {
                    shell_launcher::activate(&[front]);
                }
                let clipboard = action == Action::ClipboardHistory;
                let _ = thread::Builder::new().name("panel".into()).spawn(move || {
                    thread::sleep(Duration::from_millis(180));
                    if clipboard {
                        shell_launcher::open_clipboard_history();
                    } else {
                        shell_launcher::open_emoji_panel();
                    }
                });
            }
            Action::WebSearch(query) => {
                self.close_keyboard_drawers();
                let encoded: String = query
                    .bytes()
                    .map(|b| match b {
                        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                            (b as char).to_string()
                        }
                        b' ' => "+".to_string(),
                        _ => format!("%{b:02X}"),
                    })
                    .collect();
                open_uri(&format!("https://www.google.com/search?q={encoded}"));
            }
            Action::ShelfRemove(path) => {
                self.state.shelf.remove(&path);
                self.state.shelf.save();
                self.mark_all_dirty();
            }
            Action::ShelfClear => {
                self.state.shelf.clear();
                self.state.shelf.save();
                self.mark_all_dirty();
            }
            Action::ShelfScroll(step) => {
                let shelf = &mut self.state.shelf;
                let last = shelf.items.len().saturating_sub(1);
                shelf.first = shelf.first.saturating_add_signed(step as isize).min(last);
                self.mark_all_dirty();
            }
            Action::OpenPath(path) => {
                self.close_keyboard_drawers();
                shell_launcher::open_detached(&path.display().to_string());
            }
            Action::LauncherSelect(index) => {
                self.launcher.selected = index.min(self.launcher.items.len().saturating_sub(1));
                self.mark_all_dirty();
            }
            Action::Session(action) => self.session_action(action),
            Action::ConfirmPower => {
                let Some(pending) = self.state.confirm_power.take() else {
                    return;
                };
                self.release_confirm_focus();
                self.run_session(pending.action);
            }
            Action::CancelPower => {
                if self.state.confirm_power.take().is_some() {
                    self.release_confirm_focus();
                    self.mark_all_dirty();
                }
            }
            Action::IgnoreClick => {}
            Action::TimerStart(minutes) => {
                let total = Duration::from_secs(u64::from(minutes) * 60);
                self.state.timer = Some(crate::state::Countdown {
                    ends: Instant::now() + total,
                    total,
                });
                self.state.timer_done = None;
                self.mark_all_dirty();
            }
            Action::TimerAdd(minutes) => {
                if let Some(timer) = &mut self.state.timer {
                    let more = Duration::from_secs(u64::from(minutes) * 60);
                    timer.ends += more;
                    timer.total += more;
                }
                self.mark_all_dirty();
            }
            Action::TimerStop => {
                self.state.timer = None;
                self.mark_all_dirty();
            }
            Action::TimerDismiss => {
                self.state.timer_done = None;
                norbanner_shell::sound::stop();
                self.mark_all_dirty();
            }
            Action::ActivateApp { desktop, windows } => self.activate_app(desktop, &windows),
            Action::StepDesktop(delta) => desktops::step(delta),
            Action::Media(control) => {
                if let (Some(watch), Some(track)) = (&self.media, &self.state.media) {
                    watch.send(track, control);
                }
            }
            Action::ToggleLyrics => {
                self.save_config(|c| c.dashboard.lyrics = !c.dashboard.lyrics);
                self.sync_lyrics();
                self.mark_all_dirty();
            }
            Action::LyricsOffset(step) => {
                if let Some(track) = &self.state.media {
                    let Some(song) = song_of(track) else {
                        return;
                    };
                    let offset = self.lyrics_offsets.entry(song).or_insert(0);
                    *offset = (*offset + step * 250).clamp(-10_000, 10_000);
                }
                self.sync_lyrics();
            }
            Action::ToggleMute => {
                if let Some(audio) = &mut self.audio {
                    let _ = audio.toggle_mute();
                }
            }
            Action::VolumeStep(delta) => {
                if let Some(audio) = &mut self.audio
                    && let Some(volume) = self.state.volume
                {
                    let step = (self.config.services.audio_increment * 100.0).round() as i32;
                    let max = (self.config.services.max_volume * 100.0).round() as i32;
                    let next = (i32::from(volume.percent) + delta * step).clamp(0, max);
                    // Changing the level unmutes, as Windows' volume keys do.
                    if volume.muted && delta != 0 {
                        let _ = audio.toggle_mute();
                    }
                    if audio.set_percent(next as u8).is_ok()
                        && let Some(volume) = &mut self.state.volume
                    {
                        // At once, not when Windows reports it: quick
                        // presses each take a step from the last one.
                        volume.percent = next as u8;
                        volume.muted = false;
                    }
                }
                self.show_osd();
            }
            Action::BrightnessStep(monitor, delta) => {
                let step = self.config.services.brightness_increment;
                if let Some(value) = self.state.brightness.get(&monitor).copied() {
                    self.set_brightness(monitor, value + delta as f32 * step);
                }
                self.show_osd();
            }
            // A double click on its tray icon, as in Windows' own tray.
            Action::OpenTrayApp(path)
                if crate::tray_host::click(&path, crate::tray_host::Click::Open) =>
            {
                for screen in &mut self.screens {
                    screen
                        .tray
                        .set(false, self.config.appearance.anim(), Instant::now());
                }
                self.mark_all_dirty();
            }
            Action::OpenTrayApp(path) => {
                // Its window if it has one open; otherwise open the program
                // again, which brings most tray apps back.
                let window = self
                    .state
                    .desktop_apps
                    .iter()
                    .flatten()
                    .find(|app| app.app_id.eq_ignore_ascii_case(&path))
                    .and_then(|app| app.windows.first().copied());
                match window {
                    Some(hwnd) => self.perform(Action::FocusWindow(hwnd)),
                    None => {
                        shell_launcher::open_detached(&path);
                    }
                }
                for screen in &mut self.screens {
                    screen
                        .tray
                        .set(false, self.config.appearance.anim(), Instant::now());
                }
                self.mark_all_dirty();
            }
            Action::CloseTrayApp(path) => {
                // It leaves the bubble at once; the list is read again once
                // the app has closed.
                self.state.tray.retain(|app| app.path != path);
                self.mark_all_dirty();
                let tx = self.work_tx.clone();
                let control = self.control.0 as isize;
                let _ = thread::Builder::new()
                    .name("tray-quit".into())
                    .spawn(move || {
                        norbanner_shell::tray_apps::quit(&path);
                        // SAFETY: COM for this worker thread only (icons decode with WIC).
                        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                        let _ = tx.send(Work::Tray(norbanner_shell::tray_apps::running()));
                        // SAFETY: As in `start_workers`.
                        unsafe {
                            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                Some(HWND(control as *mut _)),
                                WM_WORKER,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    });
            }
            Action::ShowTrayBubble => {
                // The bubble already opens on hover; a click (or a touch)
                // opens it too, on the screen under the pointer, closing a
                // panel it would cover.
                if self.screens.iter().any(|s| {
                    s.wifi.wanted
                        || s.bluetooth.wanted
                        || s.battery.wanted
                        || s.launcher.wanted
                        || s.session.wanted
                }) {
                    self.close_keyboard_drawers();
                }
                if let Some(i) = self.pointer_screen() {
                    self.screens[i].session.close_now();
                    let scale = self.config.appearance.anim();
                    let screen = &mut self.screens[i];
                    if !screen.tray.wanted {
                        screen.tray.set(true, scale, Instant::now());
                        screen.dirty = true;
                        self.request_tray();
                    }
                }
            }
            Action::OpenNetworkSettings => open_uri("ms-settings:network"),
            Action::OpenBluetoothSettings => open_uri("ms-settings:bluetooth"),
            Action::OpenSoundSettings => open_uri("ms-settings:sound"),
            Action::OpenPowerSettings => {
                self.close_battery();
                open_uri("ms-settings:powersleep");
            }
            Action::OpenDateSettings => open_uri("ms-settings:dateandtime"),
            Action::TaskManager => {
                shell_launcher::open_detached("taskmgr.exe");
            }
            Action::AppVolumeStep(id, delta) => {
                let step = self.config.services.audio_increment;
                let job = self.state.mixer.iter_mut().find(|a| a.id == id).map(|app| {
                    app.level = (app.level + delta as f32 * step).clamp(0.0, 1.0);
                    if app.level > 0.0 {
                        app.muted = false;
                    }
                    MixerJob::SetLevel(app.path.clone(), app.level)
                });
                if let Some(job) = job {
                    self.mixer_job(job);
                }
                self.show_osd();
                self.mark_mixer_dirty();
            }
            Action::SetAudioDevice(id) => {
                if norbanner_shell::audio_devices::set_default(&id) {
                    for device in self.state.outputs.iter_mut().chain(&mut self.state.inputs) {
                        if device.id == id {
                            device.default = true;
                        }
                    }
                    // The other devices of its kind are no longer the default.
                    let is_output = self.state.outputs.iter().any(|d| d.id == id);
                    let list = if is_output {
                        &mut self.state.outputs
                    } else {
                        &mut self.state.inputs
                    };
                    for device in list.iter_mut() {
                        device.default = device.id == id;
                    }
                    // A new microphone: the test listens to it instead.
                    if !is_output && self.mic_test.is_some() {
                        self.mic_test = Some(norbanner_shell::audio_devices::MicTest::start());
                    }
                }
                // Fresh lists and levels for the new device.
                self.mixer_asked = None;
                self.request_mixer_refresh(Instant::now());
                self.show_osd();
                self.mark_mixer_dirty();
            }
            Action::ToggleMicTest => {
                self.mic_test = match self.mic_test.take() {
                    Some(_) => None,
                    None => Some(norbanner_shell::audio_devices::MicTest::start()),
                };
                self.state.mic_level = self.mic_test.as_ref().map(|_| 0.0);
                self.show_osd();
                self.mark_mixer_dirty();
            }
            Action::OpenSpatialSound => {
                open_uri("ms-settings:sound-defaultoutputproperties");
            }
            Action::MixerMute(id) => {
                let job = self.state.mixer.iter_mut().find(|a| a.id == id).map(|app| {
                    // The UI follows the click at once; the worker applies
                    // it and the next look corrects it if Windows refused.
                    app.muted = !app.muted;
                    MixerJob::SetMute(app.path.clone(), app.muted)
                });
                if let Some(job) = job {
                    self.mixer_job(job);
                }
                self.show_osd();
                self.mark_mixer_dirty();
            }
            Action::ToggleWifi => self.toggle_wifi(),
            Action::WifiRefresh => {
                if !self.state.wifi.scanning {
                    self.wifi_work(|| None);
                    self.mark_all_dirty();
                }
            }
            Action::WifiRadio(on) => {
                if let Some(report) = &mut self.state.wifi.report {
                    report.on = on;
                    if !on {
                        report.networks.clear();
                    }
                }
                self.state.wifi.selected = None;
                self.mark_all_dirty();
                self.wifi_work(move || {
                    norbanner_shell::wifi::set_radio(on);
                    None
                });
            }
            Action::WifiSelect(ssid) => {
                let view = &mut self.state.wifi;
                if view.selected.as_deref() == Some(ssid.as_str()) {
                    view.selected = None;
                } else {
                    view.asks_password = view.report.as_ref().is_some_and(|r| {
                        r.networks
                            .iter()
                            .any(|n| n.ssid == ssid && n.secured && !n.saved && !n.connected)
                    });
                    view.selected = Some(ssid);
                }
                view.password.clear();
                view.problem = None;
                view.reveal = false;
                self.mark_all_dirty();
            }
            Action::WifiConnect => self.wifi_connect(),
            Action::WifiDisconnect => {
                self.state.wifi.selected = None;
                self.mark_all_dirty();
                self.wifi_work(|| {
                    norbanner_shell::wifi::disconnect();
                    None
                });
            }
            Action::WifiForget(ssid) => {
                self.state.wifi.selected = None;
                self.mark_all_dirty();
                self.wifi_work(move || {
                    norbanner_shell::wifi::forget(&ssid);
                    None
                });
            }
            Action::WifiReveal => {
                self.state.wifi.reveal = !self.state.wifi.reveal;
                self.mark_all_dirty();
            }
            Action::OpenLocationSettings => {
                self.close_keyboard_drawers();
                open_uri("ms-settings:privacy-location");
            }
            Action::OpenPlayer => self.open_player(),
            Action::ToggleBluetooth => self.toggle_bluetooth(),
            Action::ToggleBattery => self.toggle_battery(),
            Action::ToggleKeyboard => self.toggle_keyboard(),
            Action::SetKeyboard(layout) => {
                self.set_keyboard(layout);
                // A moment to see the mark move.
                self.show_keyboard_languages(KEYBOARD_LEFT);
            }
            Action::OpenKeyboardSettings => {
                self.close_keyboard_languages();
                open_uri("ms-settings:regionlanguage");
            }
            Action::BluetoothSearch => {
                if !self.state.bt_panel.searching {
                    self.bluetooth_work(|| None, true);
                    self.mark_all_dirty();
                }
            }
            Action::BluetoothRadio(on) => {
                if let Some(report) = &mut self.state.bt_panel.report {
                    report.on = on;
                    if !on {
                        report.devices.clear();
                    }
                }
                self.state.bt_panel.selected = None;
                self.mark_all_dirty();
                self.bluetooth_work(
                    move || {
                        norbanner_shell::bluetooth::set_radio(on);
                        None
                    },
                    on,
                );
            }
            Action::BluetoothSelect(id) => {
                let view = &mut self.state.bt_panel;
                view.selected = if view.selected.as_deref() == Some(id.as_str()) {
                    None
                } else {
                    Some(id)
                };
                view.problem = None;
                self.mark_all_dirty();
            }
            Action::BluetoothPair(id) => {
                self.state.bt_panel.busy = Some(id.clone());
                self.state.bt_panel.problem = None;
                self.mark_all_dirty();
                self.bluetooth_work(
                    move || {
                        let ok = norbanner_shell::bluetooth::pair(&id);
                        Some(Work::BluetoothDone(id, ok, "bt_pair_failed"))
                    },
                    false,
                );
            }
            Action::BluetoothUnpair(id) => {
                self.state.bt_panel.busy = Some(id.clone());
                self.state.bt_panel.problem = None;
                self.mark_all_dirty();
                self.bluetooth_work(
                    move || {
                        let ok = norbanner_shell::bluetooth::unpair(&id);
                        Some(Work::BluetoothDone(id, ok, "bt_unpair_failed"))
                    },
                    false,
                );
            }
            Action::BluetoothSwitch(id, connect) => {
                let container = self.state.bt_panel.report.as_ref().and_then(|r| {
                    r.devices
                        .iter()
                        .find(|d| d.id == id)
                        .and_then(|d| d.container)
                });
                if let Some(container) = container {
                    self.state.bt_panel.busy = Some(id.clone());
                    self.state.bt_panel.problem = None;
                    self.mark_all_dirty();
                    self.bluetooth_work(
                        move || {
                            let ok = norbanner_shell::bluetooth::switch_audio(container, connect);
                            // The link takes a moment to come up or go down.
                            thread::sleep(Duration::from_secs(4));
                            Some(Work::BluetoothDone(id, ok, "bt_switch_failed"))
                        },
                        false,
                    );
                }
            }
            Action::ToggleMixer => {
                let (scale, now) = (self.config.appearance.anim(), Instant::now());
                let mut opened = false;
                if let Some(i) = self.pointer_screen() {
                    let screen = &mut self.screens[i];
                    let open = !screen.mixer.wanted;
                    screen.mixer.set(open, scale, now);
                    screen.dirty = true;
                    opened = open;
                }
                // Fresh levels as it opens; its worker rebuilds the session
                // cache when the default sound device has changed.
                self.mixer_asked = None;
                if opened {
                    self.request_mixer_refresh(Instant::now());
                }
            }
            Action::OpenVolumeMixer => {
                // The bar's volume icon with its mixer option on: the sliders
                // come out on the pointer's screen and the mixer toggles
                // beside them (a second click closes it), as ToggleMixer with
                // the OSD showing.
                self.show_osd();
                let (scale, now) = (self.config.appearance.anim(), Instant::now());
                let mut opened = false;
                if let Some(i) = self.pointer_screen() {
                    let screen = &mut self.screens[i];
                    let open = !screen.mixer.wanted;
                    screen.mixer.set(open, scale, now);
                    screen.dirty = true;
                    opened = open;
                }
                // Fresh levels as it opens, as ToggleMixer does.
                self.mixer_asked = None;
                if opened {
                    self.request_mixer_refresh(Instant::now());
                }
            }
            Action::OpenSettings => {
                self.close_keyboard_drawers();
                if !self.config.launcher.settings_seen {
                    // Found: its button in the launcher stops glowing.
                    self.save_config(|c| c.launcher.settings_seen = true);
                }
                if !settings_dev_server_available() {
                    norbanner_shell::log::line(
                        "Settings dev server is unavailable; opening shell configuration",
                    );
                    open_uri(&self.config_path.display().to_string());
                } else {
                    match settings_exe() {
                        Some(path) => {
                            if let Err(error) = std::process::Command::new(path).spawn() {
                                norbanner_shell::log::line(&format!(
                                    "could not open Settings: {error}"
                                ));
                                open_uri(&self.config_path.display().to_string());
                            }
                        }
                        None => open_uri(&self.config_path.display().to_string()),
                    }
                }
            }
            Action::StarChoose(yes) => {
                if let Some(overlay) = self.state.overlay
                    && overlay.waiting(Instant::now())
                    && overlay.says_no() == yes
                {
                    self.state.overlay = Some(overlay.toggled(Instant::now()));
                }
                self.perform(Action::StarPlay);
            }
            // NO at the start: plain Windows, its taskbar back, and the
            // shell leaves.
            Action::StarPlay
                if self
                    .state
                    .overlay
                    .is_some_and(|o| o.says_no() && o.waiting(Instant::now())) =>
            {
                crate::hotkeys::set_star_play(false);
                self.state.overlay = None;
                self.return_to_windows = true;
                self.quit = true;
            }
            Action::StarPlay => {
                // YES: going in starts now (once).
                if let Some(crate::modules::overlay::Overlay::StarPlay {
                    start,
                    pressed: None,
                    ..
                }) = self.state.overlay
                    && self
                        .state
                        .overlay
                        .is_some_and(|o| o.waiting(Instant::now()))
                {
                    self.state.overlay = Some(crate::modules::overlay::Overlay::StarPlay {
                        start,
                        pressed: Some(Instant::now()),
                        no: false,
                    });
                    crate::hotkeys::set_star_play(false);
                    self.mark_all_dirty();
                }
            }
            Action::InstallUpdate => {
                // Settings downloads and installs it in the background and
                // tells the bubble how far it got ("update progress …").
                let started = settings_exe().is_some_and(|settings| {
                    std::process::Command::new(settings)
                        .arg("--install-update")
                        .spawn()
                        .is_ok()
                });
                if started {
                    self.state.update_status =
                        crate::modules::update::UpdateStatus::Downloading(0.0);
                } else {
                    // Settings shows the update and installs it there.
                    self.state.update = None;
                    self.perform(Action::OpenSettings);
                }
                self.mark_all_dirty();
            }
            Action::DismissUpdate => {
                // "Later": the bubble goes, the update stays pending.
                let done = self.state.update_status == crate::modules::update::UpdateStatus::Done;
                if self.state.update.take().is_some() && !done {
                    self.update_check.snoozed = Some(SystemTime::now() + UPDATE_SNOOZE);
                    self.update_check
                        .save(&update_check_path(&self.config_path));
                }
                self.state.update_status = crate::modules::update::UpdateStatus::Offered;
                self.update_done = None;
                self.mark_all_dirty();
            }
            Action::FocusWindow(hwnd) => shell_launcher::activate(&[hwnd]),
            Action::CloseWindow(hwnd) => shell_launcher::close(&[hwnd]),
            // The bars follow within a second (see `tick`).
            Action::MoveWindows { windows, monitor } => {
                shell_launcher::move_to_monitor(&windows, monitor);
            }
            Action::TogglePin(app_id) => self.toggle_pin(&app_id),
            Action::NewFolder => self.ask_folder_name(None),
            Action::OpenFolder(k) => {
                if let Some(i) = self.pointer_screen() {
                    let scale = self.config.appearance.anim();
                    let screen = &mut self.screens[i];
                    screen.bar_state.folder_open = Some(k);
                    screen.folder.set(true, scale, Instant::now());
                    screen.dirty = true;
                }
            }
            Action::CreateFolder(name) => {
                let renaming = self.renaming_folder.take();
                self.save_config(|c| match renaming.and_then(|k| c.bar.folders.get_mut(k)) {
                    Some(folder) => folder.name = name,
                    None => c.bar.folders.push(norbanner_config::BarFolder {
                        name,
                        apps: Vec::new(),
                    }),
                });
                self.close_keyboard_drawers();
                self.mark_all_dirty();
            }
            Action::Desk(action) => self.desk_perform(action),
            Action::CalendarMonth(delta) => {
                for screen in &mut self.screens {
                    if screen.dashboard.wanted {
                        screen.dash_state.month_offset += delta;
                        screen.dirty = true;
                    }
                }
            }
            Action::SetWallpaper(path) => self.set_wallpaper(path),
            Action::NextWallpaper => self.next_wallpaper(),
            Action::PickLiveWallpaper => {
                self.close_keyboard_drawers();
                self.pick_live_wallpaper(self.control);
            }
            Action::StopLiveWallpaper => self.stop_live_wallpaper(),
            Action::ChooseWallpaperFolder => {
                self.close_keyboard_drawers();
                self.choose_wallpaper_folder(self.control);
            }
            Action::ToggleDesktopIcons => {
                let on = !self.config.desktop.icons;
                self.config.desktop.icons = on;
                self.save_config(|c| c.desktop.icons = on);
                self.request_desk_items();
            }
            Action::SetVariant(variant) => {
                self.save_config(|c| c.theme.variant = variant);
                self.recompute_theme();
                self.launcher.refresh(&self.state.apps, &self.config);
                self.launcher
                    .set_status(crate::modules::launcher::Status::Done(
                        strings::word("cmd_done").into(),
                    ));
            }
            Action::SetMode(dark) => {
                self.save_config(|c| c.theme.mode = if dark { Mode::Dark } else { Mode::Light });
                self.recompute_theme();
                self.launcher
                    .set_status(crate::modules::launcher::Status::Done(
                        strings::word("cmd_done").into(),
                    ));
            }
            Action::CopyText(text) => {
                copy_to_clipboard(self.control, &text);
                self.close_keyboard_drawers();
            }
            Action::Quit => self.quit = true,
            Action::ReturnToWindows => {
                self.close_keyboard_drawers();
                if confirm(
                    strings::word("return_windows_title"),
                    strings::word("return_windows_body"),
                ) {
                    self.return_to_windows = true;
                    self.quit = true;
                }
            }
            Action::ToggleLiquidGlass => {
                self.save_config(|c| c.theme.liquid_glass = !c.theme.liquid_glass);
                self.recompute_theme();
                self.launcher
                    .set_status(crate::modules::launcher::Status::Done(
                        strings::word("cmd_done").into(),
                    ));
            }
            Action::ToggleNeon => {
                let on = !self.config.appearance.neon_frame;
                self.save_config(|c| c.appearance.neon_frame = on);
                self.keep_spectrum();
                self.launcher
                    .set_status(crate::modules::launcher::Status::Done(
                        strings::word(if on { "neon_on" } else { "neon_off" }).into(),
                    ));
            }
        }
        self.mark_all_dirty();
    }

    /// Brings the app that is playing to the front, on whatever desktop it
    /// is; opens it when it has no window.
    fn open_player(&mut self) {
        let Some(source) = self.state.media.as_ref().map(|t| t.app.clone()) else {
            return;
        };
        if source.is_empty() {
            return;
        }
        let found = self
            .state
            .desktop_apps
            .iter()
            .enumerate()
            .find_map(|(desktop, apps)| {
                apps.iter()
                    .find(|app| plays_from(&app.app_id, &source))
                    .map(|app| (desktop, app.windows.clone()))
            });
        self.close_keyboard_drawers();
        match found {
            Some((desktop, windows)) if !windows.is_empty() => {
                if desktop == self.state.desktops.current {
                    shell_launcher::activate(&windows);
                } else {
                    self.pending_activation = Some((desktop, windows));
                    desktops::go_to(desktop);
                }
            }
            _ => {
                // No window: open it (Store and web apps by their id).
                let id = if source.to_lowercase().ends_with(".exe") {
                    source
                } else {
                    format!("shell:AppsFolder\\{source}")
                };
                self.perform(Action::Launch(id));
            }
        }
    }

    /// Win+1 … Win+9: that app of the bar, counting the current desktop's as
    /// they show. Opened if it is not; in front already, its next window, or
    /// put away when it has only one. `new`: another window of it.
    fn app_key(&mut self, index: usize, new: bool) {
        let desktop = self.state.desktops.current;
        // With a bar per monitor, the one under the pointer, or the one
        // showing the numbers.
        let monitor = self
            .state
            .numbers_on
            .filter(|_| self.state.app_numbers)
            .or_else(|| self.pointer_screen().map(|i| self.screens[i].monitor));
        let Some(app) = monitor.and_then(|monitor| {
            let mut apps = self.state.bar_apps(&self.config, monitor);
            let list = apps.get_mut(desktop).filter(|list| index < list.len())?;
            Some(list.swap_remove(index))
        }) else {
            return;
        };
        let windows = if app.windows.is_empty() {
            &app.elsewhere
        } else {
            &app.windows
        };
        self.close_keyboard_drawers();
        // Windows lets only who had the last input bring a window forward,
        // and the hook kept this key from everybody.
        shell_launcher::claim_input();
        if new {
            self.perform(Action::Launch(app.app_id));
        } else if windows.is_empty() {
            let now = Instant::now();
            if !starting(self.app_key_launch.as_ref(), &app.app_id, now) {
                self.app_key_launch = Some((app.app_id.clone(), now));
                self.perform(Action::Launch(app.app_id));
            }
        } else {
            self.activate_app(desktop, windows);
        }
    }

    /// Shows on the bar's apps the number that opens each, or hides them.
    fn show_app_numbers(&mut self, show: bool) {
        if self.state.app_numbers != show {
            self.state.app_numbers = show;
            self.state.numbers_on = (show && self.state.bars_differ(&self.config))
                .then(|| self.pointer_screen().map(|i| self.screens[i].monitor))
                .flatten();
            hotkeys::set_numbers_shown(show);
            self.mark_all_dirty();
        }
    }

    fn activate_app(&mut self, desktop: usize, windows: &[isize]) {
        if windows.is_empty() {
            return;
        }
        if desktop != self.state.desktops.current {
            // Activating a window on another desktop does not always switch
            // there: switch first, then activate when the switch lands.
            self.pending_activation = Some((desktop, windows.to_vec()));
            desktops::go_to(desktop);
            return;
        }
        // Just minimized, with nothing else to go to, Windows still calls it
        // the one in front: it has to come back then, not go away again.
        let front = Some(tracker::foreground_window()).filter(|&hwnd| {
            // SAFETY: A read-only query; a window that is gone reads as false.
            !unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(HWND(hwnd as *mut _)) }
                .as_bool()
        });
        match windows.iter().position(|&w| Some(w) == front) {
            // In front with one window: minimize, as the taskbar does.
            Some(_) if windows.len() == 1 => shell_launcher::minimize(windows),
            // In front with several: the next one.
            Some(i) => shell_launcher::activate(&[windows[(i + 1) % windows.len()]]),
            None => shell_launcher::activate(windows),
        }
    }

    fn set_brightness(&mut self, monitor: isize, value: f32) {
        let value = value.clamp(0.0, 1.0);
        self.state.brightness.insert(monitor, value);
        if let Some(tx) = &self.brightness_tx {
            let _ = tx.send((monitor, Some(value)));
        }
        self.mark_all_dirty();
    }

    fn slide(&mut self, drag: Drag, x: f32, y: f32) {
        let value = if drag.horizontal {
            (x - drag.rect.x) / drag.rect.w
        } else {
            (drag.rect.bottom() - y) / drag.rect.h
        }
        .clamp(0.0, 1.0);
        match drag.slider {
            Slider::Volume => {
                if let Some(audio) = &mut self.audio {
                    let max = self.config.services.max_volume;
                    let _ = audio.set_percent((value * max * 100.0).round() as u8);
                }
            }
            Slider::Brightness(monitor) => self.set_brightness(monitor, value),
            Slider::MediaSeek => {
                if let (Some(watch), Some(track)) = (&self.media, &self.state.media) {
                    watch.seek(track, value);
                }
            }
            Slider::App(id) => {
                let job = self.state.mixer.iter_mut().find(|a| a.id == id).map(|app| {
                    app.level = value;
                    if value > 0.0 {
                        app.muted = false;
                    }
                    MixerJob::SetLevel(app.path.clone(), value)
                });
                if let Some(job) = job {
                    // The worker coalesces this drag's values, so the UI
                    // never waits for audio COM on every pointer move.
                    self.mixer_job(job);
                }
                self.mark_mixer_dirty();
            }
        }
        // A slider of another panel leaves the edge's alone.
        if let Some(i) = self.pointer_screen()
            && self.screens[i].osd.wanted
        {
            let delay = Duration::from_millis(u64::from(self.config.osd.hide_delay));
            self.screens[i].osd_state.until = Some(Instant::now() + delay);
        }
    }

    fn command(&mut self, command: &str) {
        let words: Vec<&str> = command.split_whitespace().collect();
        match words.as_slice() {
            ["drawers", "close"] => self.perform(Action::CloseDrawers),
            ["drawers", verb, name, ..] | [name, verb]
                if matches!(*verb, "toggle" | "open" | "close") =>
            {
                let name = name.trim();
                let open_now = match name {
                    "launcher" => self.screens.iter().any(|s| s.launcher.wanted),
                    "session" => self.screens.iter().any(|s| s.session.wanted),
                    "dashboard" => self.screens.iter().any(|s| s.dashboard.wanted),
                    "wifi" => self.screens.iter().any(|s| s.wifi.wanted),
                    "bluetooth" => self.screens.iter().any(|s| s.bluetooth.wanted),
                    "battery" => self.screens.iter().any(|s| s.battery.wanted),
                    _ => false,
                };
                let want = match *verb {
                    "open" => true,
                    "close" => false,
                    _ => !open_now,
                };
                if want != open_now {
                    match name {
                        "launcher" => self.toggle_launcher(),
                        "session" => self.toggle_session(),
                        "dashboard" => self.toggle_dashboard(),
                        "wifi" => self.toggle_wifi(),
                        "bluetooth" => self.toggle_bluetooth(),
                        "battery" => self.toggle_battery(),
                        _ => {}
                    }
                }
            }
            ["quit"] => self.quit = true,
            ["reload"] => self.reload_config(),
            ["apps", "reload"] => self.reload_apps(),
            ["osd", "show"] => self.show_osd(),
            ["osd", "mixer"] => {
                self.show_osd();
                if !self.screens.iter().any(|s| s.mixer.wanted) {
                    self.perform(Action::ToggleMixer);
                }
            }
            ["update", "available", version] => self.update_available(version),
            ["update", "progress", done] => {
                if let Ok(done) = done.parse::<f32>()
                    && self.state.update.is_some()
                {
                    self.state.update_status =
                        crate::modules::update::UpdateStatus::Downloading(done.clamp(0.0, 1.0));
                    self.mark_all_dirty();
                }
            }
            ["update", "installing"] if self.state.update.is_some() => {
                self.state.update_status = crate::modules::update::UpdateStatus::Installing;
                self.mark_all_dirty();
            }
            ["update", "failed"] if self.state.update.is_some() => {
                self.state.update_status = crate::modules::update::UpdateStatus::Failed;
                self.mark_all_dirty();
            }
            ["wallpaper", "set", rest @ ..] => {
                self.perform(Action::SetWallpaper(PathBuf::from(rest.join(" "))))
            }
            ["scheme", "variant", v] => self.perform(Action::SetVariant((*v).to_string())),
            ["scheme", "mode", m] => self.perform(Action::SetMode(*m != "light")),
            ["mpris", "playPause"] => self.perform(Action::Media(Control::PlayPause)),
            ["mpris", "next"] => self.perform(Action::Media(Control::Next)),
            ["mpris", "previous"] => self.perform(Action::Media(Control::Previous)),
            ["lyrics", "toggle"] => self.perform(Action::ToggleLyrics),
            ["desktop", "edit", on] => {
                self.perform(Action::Desk(crate::actions::Desk::Edit(*on != "off")))
            }
            ["workspace", n] => {
                if let Ok(n) = n.parse::<usize>() {
                    desktops::go_to(n.saturating_sub(1));
                }
            }
            _ => {}
        }
    }

    // ---- events ----------------------------------------------------------

    pub fn handle(&mut self, event: Event) {
        let now = Instant::now();
        let confirming = self.state.confirm_power.is_some();
        // While the power confirmation shows, desktop windows stay out of the
        // way: the modal on the screens owns the pointer.
        if confirming {
            let on_desk = match &event {
                Event::MouseMove { hwnd, .. }
                | Event::MouseDown { hwnd, .. }
                | Event::MouseUp { hwnd, .. }
                | Event::Wheel { hwnd, .. }
                | Event::Deactivated { hwnd } => self.desk_index(*hwnd).is_some(),
                _ => false,
            };
            if on_desk {
                return;
            }
        }
        // The desktop's own windows.
        match event {
            Event::MouseMove { hwnd, x, y } if let Some(i) = self.desk_index(hwnd) => {
                return self.desk_mouse_move(i, x, y);
            }
            Event::MouseDown { hwnd, x, y, right } if let Some(i) = self.desk_index(hwnd) => {
                return self.desk_mouse_down(i, x, y, right);
            }
            Event::MouseUp { hwnd, x, y, right } if let Some(i) = self.desk_index(hwnd) => {
                return self.desk_mouse_up(i, x, y, right);
            }
            Event::Wheel { hwnd, x, y, delta } if let Some(i) = self.desk_index(hwnd) => {
                self.desk_wheel(i, x, y, delta);
                self.desk_scroll(i, x, y, delta);
            }
            Event::Deactivated { hwnd } if self.desk_index(hwnd).is_some() => {
                return self.finish_note();
            }
            Event::Key { vk, ctrl, .. } if !confirming && self.note_key(vk, ctrl) => return,
            Event::Char(c) if !confirming && self.note_char(c) => return,
            _ => {}
        }
        match event {
            // The power confirmation owns the input: shortcuts and typing do
            // not reach the UI behind it. Enter and Escape are handled by
            // `key`, and pointer events land on the modal's own hits.
            Event::SuperTap
            | Event::Hotkey(_)
            | Event::Workspace(_)
            | Event::AppKey { .. }
            | Event::WinKey(_)
            | Event::VolumeKey(_)
            | Event::LanguageKey(_)
            | Event::Char(_)
                if confirming => {}
            Event::MouseMove { hwnd, x, y } => {
                if let Some(i) = self.screen_index(hwnd) {
                    let (lx, ly) = self.screens[i].to_logical(x, y);
                    if !confirming {
                        if let Some(drag) = self.screens[i].drag {
                            self.slide(drag, lx, ly);
                        }
                        self.drag_pin(i, lx, ly);
                        self.drag_to_bar(i, lx, ly);
                        self.drag_from_shelf(i, lx, ly);
                    }
                    self.pointer_moved(i, Some((lx, ly)));
                }
            }
            Event::MouseDown { hwnd, x, y, right } => {
                let Some(i) = self.screen_index(hwnd) else {
                    return;
                };
                let (lx, ly) = self.screens[i].to_logical(x, y);
                let screen = &mut self.screens[i];
                screen.pointer = Some((lx, ly));
                if right {
                    return;
                }
                if confirming {
                    // Only the confirmation's own hits answer while it shows.
                    let hit = screen
                        .hit_at(lx, ly, |k| matches!(k, HitKind::Click(_)))
                        .cloned();
                    screen.pressed = match hit.map(|h| h.kind) {
                        Some(HitKind::Click(action)) => Some(action),
                        _ => None,
                    };
                    screen.dirty = true;
                    return;
                }
                let hit = screen
                    .hit_at(lx, ly, |k| {
                        matches!(
                            k,
                            HitKind::Click(_) | HitKind::VSlider(_) | HitKind::HSlider(_)
                        )
                    })
                    .cloned();
                // A pinned app in the bar may be dragged to a new place.
                screen.pin_drag = screen
                    .bar_state
                    .app_tiles
                    .iter()
                    .find(|(tile, _)| tile.contains(lx, ly))
                    .and_then(|(_, app)| self.pins.iter().position(|p| p.owns(&app.app_id)))
                    .map(|index| crate::screen::PinDrag {
                        index,
                        from: (lx, ly),
                        moving: false,
                    });
                // A file on the shelf may be dragged out of Norbanner.
                screen.shelf_drag = match hit.as_ref().map(|h| &h.kind) {
                    Some(HitKind::Click(Action::OpenPath(path)))
                        if screen.dashboard.wanted && self.state.shelf.items.contains(path) =>
                    {
                        Some(crate::screen::ShelfDrag {
                            path: path.clone(),
                            from: (lx, ly),
                        })
                    }
                    _ => None,
                };
                // An app in the launcher may be dragged onto the bar.
                screen.launch_drag = match hit.as_ref().map(|h| &h.kind) {
                    Some(HitKind::Click(Action::LauncherRun(index))) => self
                        .launcher
                        .items
                        .get(*index)
                        .and_then(|item| match &item.kind {
                            crate::modules::launcher::Kind::App(id) => Some(id.clone()),
                            _ => None,
                        })
                        .map(|app_id| crate::screen::LaunchDrag {
                            app_id,
                            from: (lx, ly),
                            at: (lx, ly),
                            moving: false,
                        }),
                    _ => None,
                };
                match hit.map(|h| (h.rect, h.kind)) {
                    Some((_, HitKind::Click(action))) => screen.pressed = Some(action),
                    Some((rect, HitKind::VSlider(slider))) => {
                        let drag = Drag {
                            rect,
                            slider,
                            horizontal: false,
                        };
                        screen.drag = Some(drag);
                        self.slide(drag, lx, ly);
                    }
                    Some((rect, HitKind::HSlider(slider))) => {
                        let drag = Drag {
                            rect,
                            slider,
                            horizontal: true,
                        };
                        screen.drag = Some(drag);
                        self.slide(drag, lx, ly);
                    }
                    _ => {}
                }
                self.screens[i].dirty = true;
            }
            Event::MouseUp { hwnd, x, y, right } => {
                let Some(i) = self.screen_index(hwnd) else {
                    return;
                };
                let (lx, ly) = self.screens[i].to_logical(x, y);
                if confirming {
                    // The modal owns the pointer: let go of any drag and only
                    // answer its own buttons and scrim.
                    let screen = &mut self.screens[i];
                    screen.drag = None;
                    screen.shelf_drag = None;
                    screen.bar_drop = None;
                    screen.desk_ghost = None;
                    screen.launch_drag = None;
                    screen.pin_drag = None;
                    let pressed = screen.pressed.take();
                    screen.dirty = true;
                    let released = screen
                        .hit_at(lx, ly, |k| matches!(k, HitKind::Click(_)))
                        .and_then(|h| match &h.kind {
                            HitKind::Click(action) => Some(action.clone()),
                            _ => None,
                        });
                    if !right
                        && let (Some(pressed), Some(released)) = (pressed, released)
                        && pressed == released
                    {
                        self.perform(pressed);
                    }
                    return;
                }
                let screen = &mut self.screens[i];
                screen.drag = None;
                screen.shelf_drag = None;
                let pressed = screen.pressed.take();
                screen.dirty = true;
                screen.bar_drop = None;
                screen.desk_ghost = None;
                // An app from the launcher, or desktop items, let go: pinned
                // when over the bar; a drag elsewhere does nothing.
                let side = self.config.bar.side;
                // Over an app folder: into it, not the pins.
                let drop = screen.drop_at(lx, ly, side);
                if let Some(drag) = screen.launch_drag.take().filter(|d| d.moving) {
                    match drop {
                        Some(BarDrop::Folder(k)) => self.add_to_folder(k, &drag.app_id),
                        Some(BarDrop::Pins) => self.pin_app(&drag.app_id),
                        None => {}
                    }
                    return;
                }
                if self.desk_icon_drag.as_ref().is_some_and(|d| d.moved) {
                    let drag = self.desk_icon_drag.take();
                    if let (Some(drop), Some(drag)) = (drop, drag) {
                        self.drop_on_bar(drop, &drag.ids);
                    }
                    self.mark_desks_dirty();
                    return;
                }
                let screen = &mut self.screens[i];
                // A pinned app dropped in its new place: the order is kept.
                if screen.pin_drag.take().is_some_and(|d| d.moving) {
                    let pins = self.pins.clone();
                    self.store_pins(&pins);
                    return;
                }
                if right {
                    self.app_menu(i, lx, ly, x, y);
                    return;
                }
                let released = screen
                    .hit_at(lx, ly, |k| matches!(k, HitKind::Click(_)))
                    .and_then(|h| match &h.kind {
                        HitKind::Click(action) => Some(action.clone()),
                        _ => None,
                    });
                let battery_outside = screen.battery.wanted
                    && battery_click_outside(
                        screen.placements.battery.content,
                        (lx, ly),
                        released.as_ref(),
                    );
                if battery_outside {
                    self.close_battery();
                }
                if pressed.is_none() && released.is_none() && self.click_through_frame(i, lx, ly) {
                    return;
                }
                if let (Some(pressed), Some(released)) = (pressed, released)
                    && pressed == released
                {
                    self.perform(pressed);
                }
            }
            Event::Wheel { hwnd, x, y, delta } => {
                let Some(i) = self.screen_index(hwnd) else {
                    return;
                };
                if confirming {
                    return;
                }
                let screen = &self.screens[i];
                // Wheel coordinates are screen coordinates.
                let (lx, ly) = screen.to_logical(x - screen.rect.left, y - screen.rect.top);
                let up = delta > 0;
                let target = screen
                    .hit_at(lx, ly, |k| matches!(k, HitKind::Scroll(_)))
                    .and_then(|h| match &h.kind {
                        HitKind::Scroll(action) => Some(action.clone()),
                        _ => None,
                    });
                let step = if up { 1 } else { -1 };
                match target {
                    Some(Action::VolumeStep(_)) => self.perform(Action::VolumeStep(step)),
                    Some(Action::AppVolumeStep(id, _)) => {
                        self.perform(Action::AppVolumeStep(id, step));
                    }
                    Some(Action::BrightnessStep(m, _)) => {
                        self.perform(Action::BrightnessStep(m, step))
                    }
                    Some(Action::StepDesktop(_)) => self.perform(Action::StepDesktop(-step)),
                    Some(Action::CalendarMonth(_)) => self.perform(Action::CalendarMonth(-step)),
                    Some(Action::LyricsOffset(_)) => self.perform(Action::LyricsOffset(step)),
                    Some(Action::ShelfScroll(_)) => self.perform(Action::ShelfScroll(-step)),
                    Some(Action::LauncherListScroll(_)) => {
                        self.perform(Action::LauncherListScroll(-step));
                    }
                    Some(Action::LauncherSelect(_)) => {
                        self.launcher.scroll(-step);
                        self.request_wall_thumbs();
                        self.request_visible_icons();
                        self.mark_all_dirty();
                    }
                    _ => {}
                }
            }
            // The pointer gone off the shell: what follows it closes at once.
            Event::MouseLeave { .. } => self.poll_pointer(),
            Event::Key {
                vk,
                ctrl,
                shift,
                win,
            } => self.key(vk, ctrl, shift, win),
            Event::Char(c) => {
                if self.screens.iter().any(|s| s.wifi.wanted) {
                    let view = &mut self.state.wifi;
                    if view.asks_password
                        && view.selected.is_some()
                        && view.joining.is_none()
                        && !c.is_control()
                        && view.password.chars().count() < 64
                    {
                        view.password.push(c);
                        self.mark_all_dirty();
                    }
                    return;
                }
                if self.screens.iter().any(|s| s.launcher.wanted) {
                    self.launcher.type_text(&c.to_string());
                    self.refresh_launcher();
                }
            }
            Event::Deactivated { hwnd } => {
                if self.keyboard == Some(hwnd) && self.start_replaced.is_none() {
                    self.close_keyboard_drawers();
                }
            }
            Event::Command(command) => self.command(&command),
            Event::Service(message) => self.service(message),
            Event::SettingChange { action, area } => {
                // SPI_SETDESKWALLPAPER
                if action == 0x0014 {
                    self.wallpaper_changed(false);
                }
                // SPI_SETWORKAREA: desktop icons follow the free space, and
                // a reservation Windows dropped is put back.
                if action == 0x002F {
                    for desk in &mut self.desks {
                        desk.dirty = true;
                    }
                    self.repair_reservation();
                }
                if area == "ImmersiveColorSet" {
                    self.recompute_theme();
                }
            }
            Event::DisplayChange => {
                let synced = self.sync_screens();
                self.sync_desks();
                if let Err(error) = synced {
                    norbanner_shell::log::line(&format!(
                        "could not follow the displays: {error:#}"
                    ));
                }
                self.reserve_space();
                self.mark_all_dirty();
            }
            Event::FilesOver(over) => {
                self.state.shelf.receiving = over;
                self.mark_all_dirty();
            }
            Event::FilesDropped(paths) => {
                self.state.shelf.add(paths);
                self.state.shelf.save();
                self.request_shelf_thumbs();
                self.mark_all_dirty();
            }
            Event::PointerMoved => {
                POINTER_PENDING.store(false, Ordering::Release);
                let now = Instant::now();
                self.pointer_seen = now;
                if self
                    .pointer_polled
                    .is_some_and(|at| now.duration_since(at) < POINTER_EVERY)
                {
                    // Looked a moment ago: once more shortly, for where it
                    // ends up.
                    if !self.pointer_timer {
                        self.pointer_timer = true;
                        // SAFETY: One-shot timer on our window.
                        unsafe {
                            SetTimer(
                                Some(self.control),
                                TIMER_POINTER,
                                POINTER_EVERY.as_millis() as u32,
                                None,
                            );
                        }
                    }
                } else {
                    self.pointer_polled = Some(now);
                    self.poll_pointer();
                    self.desk_poll();
                }
            }
            Event::Timer(TIMER_DWELL) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_DWELL);
                }
                self.poll_pointer();
            }
            Event::Timer(TIMER_POINTER) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_POINTER);
                }
                self.pointer_timer = false;
                self.pointer_polled = Some(Instant::now());
                self.poll_pointer();
                self.desk_poll();
            }
            Event::Timer(TIMER_POLL) => {
                let now = Instant::now();
                let dashboard_visible = self.screens.iter().any(|screen| {
                    screen.dashboard.wanted
                        && !screen.is_fullscreen
                        && screen.dash_state.page == crate::modules::dashboard::Page::Dashboard
                });
                if dashboard_visible
                    && now.duration_since(self.dashboard_tick) >= Duration::from_millis(100)
                {
                    self.dashboard_tick = now;
                    for screen in &mut self.screens {
                        if screen.dashboard.wanted
                            && !screen.is_fullscreen
                            && screen.dash_state.page == crate::modules::dashboard::Page::Dashboard
                        {
                            screen.dirty = true;
                        }
                    }
                }
                // The sound, for the visualizers and the neon frame (the
                // desktop's widgets redraw on their own while music plays).
                if let Some(spectrum) = &self.spectrum {
                    self.state.spectrum = spectrum.frame();
                    // Not behind a full-screen app, where it doesn't show.
                    let dashboard_music = self.screens.iter().any(|screen| {
                        screen.dashboard.wanted
                            && matches!(
                                screen.dash_state.page,
                                crate::modules::dashboard::Page::Dashboard
                            )
                    });
                    let neon = self.config.appearance.neon();
                    let bar_music = self.bar_music();
                    // The frame and the bar follow the music at a calmer
                    // rate than the pointer poll: each redraw covers whole
                    // screens, and 30 a second kept a core busy.
                    let every = crate::pace::frame(match self.config.appearance.performance() {
                        norbanner_config::Performance::Max => 125,
                        norbanner_config::Performance::Balanced => 66,
                        norbanner_config::Performance::Visual => 33,
                    });
                    let every = Duration::from_millis(every.into());
                    let centre = self.screens.iter().any(|s| s.session.wanted);
                    let due = dashboard_music || now.duration_since(self.music_tick) >= every;
                    if due && (neon || bar_music || dashboard_music || centre) {
                        self.music_tick = now;
                        for screen in &mut self.screens {
                            let music_page = screen.dashboard.wanted
                                && matches!(
                                    screen.dash_state.page,
                                    crate::modules::dashboard::Page::Dashboard
                                );
                            screen.dirty |=
                                !screen.is_fullscreen && (music_page || screen.session.wanted);
                            screen.tick |= !screen.is_fullscreen && (neon || bar_music);
                        }
                    }
                }
                // The charger's animation and notice run for a moment.
                if self.state.plug.is_some_and(|(_, at)| {
                    at.elapsed() < crate::modules::battery::PLUG_SHOWN + Duration::from_millis(150)
                }) {
                    for screen in &mut self.screens {
                        screen.dirty = true;
                    }
                }
                // So does a notice.
                if let Some(notice) = &self.state.notice {
                    if !notice.alive(now) {
                        self.state.notice = None;
                    }
                    for screen in &mut self.screens {
                        screen.dirty = true;
                    }
                }
                // The Wi-Fi and Bluetooth panels' spinners turn while they
                // work.
                if self.state.wifi.scanning || self.state.wifi.joining.is_some() {
                    for screen in &mut self.screens {
                        screen.dirty |= screen.wifi.wanted
                            || (screen.session.wanted && self.state.wifi.joining.is_some());
                    }
                }
                if self.state.bt_panel.searching || self.state.bt_panel.busy.is_some() {
                    for screen in &mut self.screens {
                        screen.dirty |= screen.bluetooth.wanted;
                    }
                }
                // A wallpaper's card growing and a command's status, and the
                // gallery's pictures, read as they come into view.
                if self.launcher.animating(Instant::now()) {
                    for screen in &mut self.screens {
                        screen.dirty |= screen.launcher.wanted;
                    }
                }
                if self.screens.iter().any(|s| s.launcher.wanted) {
                    self.request_wall_thumbs();
                }
                // The launcher's Settings button breathes until it is used.
                if !self.config.launcher.settings_seen {
                    for screen in &mut self.screens {
                        screen.dirty |= screen.launcher.wanted;
                    }
                }
                self.poll_pointer();
                self.desk_poll();
            }
            Event::Timer(TIMER_SECOND) => {
                self.second();
                self.look_at_corners();
                // Wallpaper Engine starting or closing, while Norbanner runs:
                // a look at the process list every few seconds (cheap).
                if self.engine_checked.elapsed() >= ENGINE_CHECK {
                    self.engine_checked = Instant::now();
                    let folder = norbanner_shell::wallpaper::engine_showing();
                    if folder.is_some() != self.state.engine {
                        // Nothing is played over it: the user is told.
                        if folder.is_some() && self.state.live {
                            self.tell(
                                crate::modules::notice::Kind::Info,
                                strings::word("wall_engine_took_over"),
                                strings::word("wall_engine_took_over_body"),
                            );
                        }
                        self.engine_changed(folder);
                        self.sync_live();
                    }
                }
                // The screen sample ages: take it again now and then, unless
                // something full-screen is in front.
                if self.config.desktop.sample_screen
                    && !self.config.desktop.wallpaper
                    && self.captured_at.elapsed() >= CAPTURE_REFRESH
                    && !full_screen_app()
                {
                    self.captured_at = Instant::now();
                    self.wallpaper_changed(true);
                }
            }
            Event::Timer(TIMER_WINDOWS) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_WINDOWS);
                }
                self.refresh_desktops();
                self.see_maximized();
                self.keep_desks_low();
                for desk in &mut self.desks {
                    desk.check_covered();
                }
            }
            Event::Timer(TIMER_WALLPAPER) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_WALLPAPER);
                }
                let force = std::mem::take(&mut self.wallpaper_forced);
                self.wallpaper_changed(force);
            }
            Event::Timer(TIMER_LYRICS) => self.sync_lyrics(),
            Event::Timer(TIMER_DESK_ANIM) => self.desk_anim_tick(),
            Event::Timer(TIMER_WAVE) => {
                for screen in &mut self.screens {
                    screen.dirty |= screen.lyrics.wanted;
                }
            }
            Event::Timer(TIMER_KEYBOARD) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_KEYBOARD);
                }
                self.poll_pointer();
            }
            Event::Timer(TIMER_START) => self.replace_start_menu(),
            Event::Timer(TIMER_LANGUAGE) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_LANGUAGE);
                }
                self.check_language();
            }
            Event::Timer(TIMER_OSD) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_OSD);
                }
                self.hover(now);
            }
            Event::Timer(TIMER_NUMBERS) => {
                // SAFETY: One-shot: stop it.
                unsafe {
                    let _ = KillTimer(Some(self.control), TIMER_NUMBERS);
                }
                self.show_app_numbers(hotkeys::win_held());
            }
            Event::Timer(_) => {}
            Event::SuperTap | Event::Hotkey(hotkeys::HOTKEY_LAUNCHER) => self.toggle_launcher(),
            Event::Hotkey(hotkeys::HOTKEY_SESSION) => self.toggle_session(),
            Event::Hotkey(id) if id >= hotkeys::HOTKEY_COMMANDS => {
                self.run_shortcut((id - hotkeys::HOTKEY_COMMANDS) as usize);
            }
            Event::Workspace(index) => desktops::go_to(index),
            Event::AppKey { index, new } => self.app_key(index, new),
            Event::WinKey(down) => {
                // SAFETY: One-shot timer on our own window.
                unsafe {
                    if down {
                        SetTimer(Some(self.control), TIMER_NUMBERS, 350, None);
                    } else {
                        let _ = KillTimer(Some(self.control), TIMER_NUMBERS);
                    }
                }
                if !down {
                    self.show_app_numbers(false);
                }
            }
            Event::VolumeKey(0) => {
                self.perform(Action::ToggleMute);
                self.show_osd();
            }
            Event::VolumeKey(step) => self.perform(Action::VolumeStep(step)),
            Event::LanguageKey(step) => {
                self.refresh_keyboard();
                if let Some(layout) = self.state.keyboard.step(step) {
                    self.set_keyboard(layout);
                    self.show_keyboard_languages(KEYBOARD_SHOWN);
                }
            }
            Event::Hotkey(_) => {}
            Event::Foreground => {
                if hotkeys::super_opens_launcher()
                    && self.config.launcher.enabled
                    && self.config.general.replace_taskbar
                    && self.start_replaced.is_none()
                    && windows_panel_in_front()
                {
                    self.start_checks = START_CHECKS;
                    self.replace_start_menu();
                }
                self.refresh_keyboard();
                self.refresh_active();
                self.keep_desks_low();
                for desk in &mut self.desks {
                    desk.check_covered();
                }
            }
            Event::WindowsChanged => {
                // Bursts of window events: refresh once they settle.
                // SAFETY: Timer on our own window.
                unsafe {
                    SetTimer(Some(self.control), TIMER_WINDOWS, 250, None);
                }
            }
            // The shell's own call for tray icons: nothing restarted, but
            // Explorer may forget the AppBars on hearing it.
            Event::TaskbarCreated if crate::tray_host::announced_recently() => {
                self.reserve_space_with(true);
            }
            Event::TaskbarCreated => {
                if self.config.general.replace_taskbar {
                    taskbar::take_over();
                }
                // Explorer restarted and forgot every AppBar.
                self.reserve_space_with(true);
                // Apps showed their icons to the new Explorer: ahead of it
                // again, the shell asks them once more.
                if let Some(host) = &self.tray_host {
                    host.keep_first();
                    host.announce();
                }
            }
            Event::CheckGpu => {
                self.check_gpu();
            }
            Event::Quit => self.quit = true,
        }
    }

    fn request_visible_icons(&self) {
        // As many as the home grid or the results ever show.
        let shown = (self.launcher.fit.get() + 2)
            .max(crate::modules::launcher::GRID_COLUMNS * crate::modules::launcher::GRID_ROWS);
        for item in self
            .launcher
            .items
            .iter()
            .skip(self.launcher.first)
            .take(shown)
        {
            if let crate::modules::launcher::Kind::App(id) = &item.kind {
                let _ = self.state.icons.get(id);
            }
        }
    }

    fn key(&mut self, vk: u16, ctrl: bool, shift: bool, win: bool) {
        // The confirmation owns the keyboard while it shows: Enter confirms,
        // Escape cancels, and nothing else reaches the UI behind it.
        if self.state.confirm_power.is_some() {
            if vk == VK_ESCAPE.0 {
                self.perform(Action::CancelPower);
            } else if vk == VK_RETURN.0 {
                self.perform(Action::ConfirmPower);
            }
            return;
        }
        // Windows owns Win+Arrow for Snap and virtual desktop navigation.
        // Do not let an active keyboard drawer treat those arrows as UI input.
        if is_windows_arrow(vk, win) {
            return;
        }
        let launcher_open = self.screens.iter().any(|s| s.launcher.wanted);
        let session_open = self.screens.iter().any(|s| s.session.wanted);
        let gallery = self.launcher.in_gallery();
        let row = crate::modules::gallery::COLUMNS as i32;
        let vk = windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk);
        if self.screens.iter().any(|s| s.wifi.wanted) && self.wifi_key(vk, ctrl) {
            return;
        }
        if self.screens.iter().any(|s| s.bluetooth.wanted) && vk == VK_ESCAPE {
            if self.state.bt_panel.selected.take().is_none() {
                self.close_keyboard_drawers();
            }
            self.mark_all_dirty();
            return;
        }
        if launcher_open {
            match vk {
                VK_ESCAPE | VK_BACK
                    if self.launcher.home
                        && self.launcher.view != crate::modules::launcher::View::Categories =>
                {
                    self.launcher
                        .show(crate::modules::launcher::View::Categories);
                }
                VK_ESCAPE => {
                    self.close_keyboard_drawers();
                    self.return_focus();
                }
                VK_RETURN => self.perform(Action::LauncherRun(self.launcher.selected)),
                VK_UP if self.launcher.home => self.launcher.move_grid(0, -1),
                VK_DOWN if self.launcher.home => self.launcher.move_grid(0, 1),
                VK_LEFT if self.launcher.home => self.launcher.move_grid(-1, 0),
                VK_RIGHT if self.launcher.home => self.launcher.move_grid(1, 0),
                VK_LEFT if gallery => self.launcher.move_selection(-1),
                VK_RIGHT if gallery => self.launcher.move_selection(1),
                VK_UP if gallery => self.launcher.move_selection(-row),
                VK_DOWN if gallery => self.launcher.move_selection(row),
                VK_PRIOR => self.launcher.page(-1),
                VK_NEXT => self.launcher.page(1),
                VK_HOME => self.launcher.move_selection(i32::MIN / 2),
                VK_END => self.launcher.move_selection(i32::MAX / 2),
                VK_UP => self.launcher.move_selection(-1),
                VK_DOWN => self.launcher.move_selection(1),
                VK_TAB => self.launcher.move_selection(if shift { -1 } else { 1 }),
                VK_BACK => {
                    self.launcher.backspace(ctrl);
                    self.refresh_launcher();
                }
                _ if ctrl && vk.0 == u16::from(b'J') => self.launcher.move_selection(1),
                _ if ctrl && vk.0 == u16::from(b'K') => self.launcher.move_selection(-1),
                _ => return,
            }
            self.request_wall_thumbs();
            self.request_visible_icons();
        } else if session_open {
            match vk {
                VK_ESCAPE => self.close_keyboard_drawers(),
                VK_UP | VK_LEFT => self.session.move_focus(-1),
                VK_DOWN | VK_RIGHT | VK_TAB => self.session.move_focus(if shift { -1 } else { 1 }),
                VK_RETURN => {
                    // Nothing chosen with the arrows: Enter does nothing.
                    if let Some(at) = self.session.focused {
                        let (action, _) = crate::modules::session::BUTTONS[at];
                        self.perform(Action::Session(action));
                    }
                }
                _ => return,
            }
        }
        self.mark_all_dirty();
    }

    fn service(&mut self, message: u32) {
        match message {
            WM_AUDIO => {
                let before = self.state.volume;
                self.state.volume = self.audio.as_mut().and_then(AudioWatch::volume);
                let dragging = self.screens.iter().any(|s| s.drag.is_some());
                if before.is_some() && before != self.state.volume && !dragging {
                    self.show_osd();
                }
            }
            WM_NETWORK => self.state.network = Some(norbanner_shell::status::network()),
            WM_BLUETOOTH => {
                self.state.bluetooth = self.bluetooth.as_ref().map(bluetooth::Monitor::is_on)
            }
            WM_MEDIA => {
                self.state.media = self.media.as_ref().and_then(media::Watch::snapshot);
                self.update_ambient();
                self.sync_lyrics();
            }
            WM_LYRICS => {
                if let Some(fetcher) = &mut self.lyrics {
                    fetcher.collect();
                }
                self.sync_lyrics();
            }
            WM_DESKTOPS => {
                if let Some(watch) = &mut self.desktops_watch {
                    watch.arm();
                }
                self.refresh_desktops();
            }
            WM_WALLPAPER => {
                if let Some(watch) = &mut self.wallpaper_watch {
                    watch.arm();
                }
                // SAFETY: One-shot timer on our window, restarted by each change.
                unsafe {
                    SetTimer(Some(self.control), TIMER_WALLPAPER, 400, None);
                }
            }
            WM_ENGINE_WALLPAPER => {
                if let Some(watch) = &mut self.engine_watch {
                    watch.arm();
                }
                // Wallpaper Engine's file changed, not Windows' wallpaper:
                // its stamp would drop the change, so force the re-read.
                self.wallpaper_forced = true;
                // SAFETY: One-shot timer on our window, restarted by each change.
                unsafe {
                    SetTimer(Some(self.control), TIMER_WALLPAPER, 400, None);
                }
            }
            WM_LOCK_KEYS => self.refresh_lock_keys(),
            WM_LANGUAGE => {
                self.refresh_keyboard();
                self.show_keyboard_languages(KEYBOARD_SHOWN);
            }
            WM_STAR_PLAY => self.perform(Action::StarPlay),
            // An arrow on Star Play: the other answer.
            WM_STAR_TOGGLE => {
                if let Some(overlay) = self.state.overlay
                    && overlay.waiting(Instant::now())
                {
                    self.state.overlay = Some(overlay.toggled(Instant::now()));
                    self.mark_all_dirty();
                }
            }
            WM_SYSTEM_OSD => {
                // The brightness keys change it behind the shell's back:
                // read it again (the volume has its own notification).
                if let Some(tx) = &self.brightness_tx {
                    for screen in &self.screens {
                        let _ = tx.send((screen.monitor, None));
                    }
                }
                self.show_osd();
            }
            WM_CONFIG => {
                self.reload_config();
                self.sync_lyrics();
            }
            crate::state::WM_ICONS => {
                if self.state.icons.receive() {
                    self.mark_all_dirty();
                }
            }
            WM_WORKER => self.receive_work(),
            _ => {}
        }
        self.mark_all_dirty();
    }

    /// Lets go of the wallpaper that was shown before the one there is now.
    fn drop_old_wallpaper(&mut self) {
        if let Some((old, ..)) = self.state.wallpaper_before.take() {
            paint::forget_image(crate::state::image_key(&format!("desk-wallpaper:{old}")));
            self.mark_desks_dirty();
        }
    }

    fn receive_work(&mut self) {
        let now = Instant::now();
        while let Ok(work) = self.work_rx.try_recv() {
            match work {
                Work::Theme(generation, source) => {
                    if !wallpaper_result_is_current(self.wallpaper_generation, generation) {
                        continue;
                    }
                    self.wallpaper_source = Some(source);
                    self.recompute_theme();
                }
                Work::Apps(apps, pins, used) => {
                    self.state.apps = Arc::new(apps);
                    self.launcher.windows_usage = used;
                    self.set_pins(pins);
                }
                Work::Pins(pins) => self.set_pins(pins),
                Work::Wallpaper(generation, image) => {
                    if !wallpaper_result_is_current(self.wallpaper_generation, generation) {
                        continue;
                    }
                    let next = self.state.wallpaper.as_ref().map_or(0, |(n, _)| n + 1);
                    self.drop_old_wallpaper();
                    // The new one fades in over the old one.
                    let fades = self.config.appearance.anim() > 0.0 && !self.state.live;
                    self.state.wallpaper_before =
                        self.state.wallpaper.take().map(|(n, old)| (n, old, now));
                    if !fades {
                        self.drop_old_wallpaper();
                    }
                    self.state.wallpaper = Some((next, Arc::new(image)));
                    self.rest_at = Some(now + REST_AFTER);
                    // The animated one it replaces can go now.
                    self.wall_reading = None;
                    self.sync_live();
                    self.mark_desks_dirty();
                    if self.config.theme.liquid_glass {
                        self.mark_all_dirty();
                    }
                }
                Work::Subject(number, image) => {
                    self.subject_wanted = None;
                    if self.state.wallpaper.as_ref().map(|(n, _)| *n) == Some(number) {
                        self.forget_subject();
                        self.state.subject = Some((number, image.map(Arc::new)));
                        // Looking for it took a lot of memory.
                        self.rest_at = Some(now + REST_AFTER);
                        self.mark_desks_dirty();
                    }
                }
                Work::DeskItems(items, layout) => self.desk_items_arrived(items, &layout),
                Work::ShelfThumb(path, image) => {
                    if let Some(image) = image
                        && self.state.shelf.items.contains(&path)
                    {
                        self.state.shelf.thumbs.insert(path, Arc::new(image));
                        self.mark_all_dirty();
                    }
                }
                Work::WallThumb(path, image) => {
                    if let Some(gallery) = &mut self.launcher.gallery {
                        gallery.arrived(&path, image);
                    }
                    for screen in &mut self.screens {
                        screen.dirty |= screen.launcher.wanted;
                    }
                }
                Work::WallpaperSet(path, ok) => self.wallpaper_set(&path, ok),
                Work::Claude(usage) => {
                    if self.state.claude.as_ref() != Some(&usage) {
                        self.state.claude = Some(usage);
                        self.mark_desks_dirty();
                    }
                }
                Work::Pinned(pin) => {
                    if !self.pins.iter().any(|p| p.id.eq_ignore_ascii_case(&pin.id)) {
                        let mut pins = self.pins.clone();
                        pins.push(pin);
                        self.store_pins(&pins);
                        self.set_pins(pins);
                    }
                }
                Work::Avatar(image) => self.state.avatar = Some(Arc::new(image)),
                Work::Logo(image) => self.state.logo = Some(Arc::new(image)),
                Work::Corners(read) => {
                    for (monitor, colours) in read {
                        for screen in &mut self.screens {
                            let far = screen
                                .corners
                                .iter()
                                .flatten()
                                .zip(colours.iter().flatten())
                                .any(|(old, new)| (old - new).abs() > 0.025);
                            if screen.monitor == monitor && far {
                                screen.corners = colours;
                                screen.dirty = true;
                            }
                        }
                    }
                }
                Work::Backdrop(generation, image) => {
                    if !wallpaper_result_is_current(self.wallpaper_generation, generation) {
                        continue;
                    }
                    let next = self.state.backdrop.as_ref().map_or(0, |(n, _)| n + 1);
                    if let Some((old, _)) = &self.state.backdrop {
                        paint::forget_image(crate::state::image_key(&format!("desk-glass:{old}")));
                    }
                    self.state.backdrop = Some((next, Arc::new(image)));
                    self.mark_all_dirty();
                }
                Work::Previews(pictures) => {
                    for (hwnd, picture) in pictures {
                        let Some(picture) = picture else { continue };
                        self.preview_counter += 1;
                        let key = crate::state::image_key(&format!(
                            "preview:{hwnd}:{}",
                            self.preview_counter
                        ));
                        if let Some((old, _)) =
                            self.state.previews.insert(hwnd, (key, Arc::new(picture)))
                        {
                            paint::forget_image(old);
                        }
                    }
                    self.mark_all_dirty();
                }
                Work::Wifi(mut report) => {
                    let view = &mut self.state.wifi;
                    view.scanning = false;
                    // Rows keep their places between scans (signals wander):
                    // the connected one first, then as they were, new ones
                    // after.
                    if let Some(old) = &view.report {
                        let rank = |ssid: &str| {
                            old.networks
                                .iter()
                                .position(|n| n.ssid == ssid)
                                .unwrap_or(usize::MAX)
                        };
                        report
                            .networks
                            .sort_by_key(|n| (!n.connected, rank(&n.ssid)));
                    }
                    // The open row stays open while its network is listed.
                    if let Some(selected) = &view.selected
                        && view.joining.is_none()
                        && !report.networks.iter().any(|n| &n.ssid == selected)
                    {
                        view.selected = None;
                    }
                    view.report = Some(report);
                    self.mark_all_dirty();
                }
                Work::Bluetooth(mut report, searched) => {
                    let view = &mut self.state.bt_panel;
                    if searched {
                        view.searching = false;
                    } else if let Some(old) = &view.report {
                        // A quick look keeps what the last search found.
                        let known: Vec<String> =
                            report.devices.iter().map(|d| d.id.clone()).collect();
                        report.devices.extend(
                            old.devices
                                .iter()
                                .filter(|d| !d.paired && !known.contains(&d.id))
                                .cloned(),
                        );
                    }
                    if let Some(selected) = &view.selected
                        && view.busy.is_none()
                        && !report.devices.iter().any(|d| &d.id == selected)
                    {
                        view.selected = None;
                    }
                    view.report = Some(report);
                    self.mark_all_dirty();
                }
                Work::BluetoothDone(id, ok, problem) => {
                    let view = &mut self.state.bt_panel;
                    view.busy = None;
                    view.problem = (!ok).then_some((id, problem));
                    self.mark_all_dirty();
                }
                Work::WifiJoined(ssid, outcome) => {
                    use norbanner_shell::wifi::Outcome;
                    let view = &mut self.state.wifi;
                    view.joining = None;
                    match outcome {
                        Outcome::Connected => {
                            if view.selected.as_deref() == Some(ssid.as_str()) {
                                view.selected = None;
                            }
                            view.problem = None;
                        }
                        Outcome::NeedsPassword => {
                            view.selected = Some(ssid);
                            view.asks_password = true;
                            view.problem = None;
                        }
                        other => {
                            view.selected = Some(ssid);
                            if other == Outcome::WrongPassword {
                                view.asks_password = true;
                            }
                            view.problem = Some(other);
                        }
                    }
                    self.mark_all_dirty();
                }
                Work::Mixer(apps) => {
                    self.mixer_pending = false;
                    let entries: Vec<crate::state::MixerEntry> = apps
                        .into_iter()
                        .map(|app| crate::state::MixerEntry {
                            id: crate::state::image_key(&format!(
                                "mixer:{}",
                                app.path.to_lowercase()
                            )),
                            key: crate::state::image_key(&format!("mixer-icon:{}", app.path)),
                            path: app.path,
                            name: app.name,
                            level: app.level,
                            muted: app.muted,
                            active: app.active,
                            icon: app.icon.map(Arc::new),
                        })
                        .collect();
                    let changed = entries.len() != self.state.mixer.len()
                        || entries.iter().zip(&self.state.mixer).any(|(a, b)| {
                            a.id != b.id
                                || a.name != b.name
                                || (a.level - b.level).abs() > 0.004
                                || a.muted != b.muted
                                || a.active != b.active
                                || a.icon.is_some() != b.icon.is_some()
                        });
                    self.state.mixer = entries;
                    if changed {
                        self.mark_mixer_dirty();
                    }
                }
                Work::AudioDevices(outputs, inputs) => {
                    if outputs != self.state.outputs || inputs != self.state.inputs {
                        self.state.outputs = outputs;
                        self.state.inputs = inputs;
                        self.mark_mixer_dirty();
                    }
                }
                Work::Tray(apps) => {
                    self.state.tray = apps
                        .into_iter()
                        .map(|app| crate::state::TrayEntry {
                            key: crate::state::image_key(&format!(
                                "tray:{}:{}",
                                app.path,
                                app.icon.as_ref().map_or(0, |i| i.bgra.len())
                            )),
                            path: app.path,
                            icon: app.icon.map(Arc::new),
                        })
                        .collect();
                    self.mark_all_dirty();
                }
                Work::Brightness(monitor, value) => {
                    self.state.brightness.insert(monitor, value);
                }
                Work::Weather(result) => {
                    self.state.weather.loading = false;
                    self.state.weather.fetched = Some(Instant::now());
                    match result {
                        Ok(report) => {
                            self.weather_error_logged = None;
                            self.state.weather.report = Some(report);
                            self.state.weather.error = None;
                        }
                        Err(error) => {
                            if self.weather_error_logged.as_deref() != Some(error.as_str()) {
                                norbanner_shell::log::line(&format!(
                                    "weather lookup failed: {error}"
                                ));
                                self.weather_error_logged = Some(error.clone());
                            }
                            self.state.weather.error = Some(error);
                        }
                    }
                    self.mark_all_dirty();
                }
            }
        }
    }

    /// Whether the bar shows the music item: only along the top or the
    /// bottom, as a side bar has no room for it.
    fn bar_music(&self) -> bool {
        matches!(self.config.bar.side, Side::Top | Side::Bottom)
            && self
                .config
                .bar
                .entries
                .iter()
                .any(|e| e.enabled && e.id == "music")
    }

    /// Starts the sound's analysis while a song plays and an audio
    /// visualizer, the neon frame, or a visible Dashboard music panel needs
    /// it; stops it otherwise.
    fn keep_spectrum(&mut self) {
        let playing = self.state.media.as_ref().is_some_and(|t| t.playing);
        let dashboard_music = self.screens.iter().any(|screen| {
            screen.dashboard.wanted
                && matches!(
                    screen.dash_state.page,
                    crate::modules::dashboard::Page::Dashboard
                )
        });
        let shown = self.config.appearance.neon()
            || (self.bar_music() && self.config.appearance.glass())
            || dashboard_music
            || self.screens.iter().any(|s| s.session.wanted)
            // Not under windows that cover the desktop.
            || (self.desks.iter().any(|d| !d.covered || d.raised())
                && self
                    .config
                    .desktop
                    .widgets
                    .iter()
                    .any(|w| w.kind == "visualizer"));
        let wanted = playing && shown;
        if wanted == self.spectrum.is_some() {
            return;
        }
        self.spectrum = wanted.then(norbanner_shell::spectrum::Spectrum::start);
        if !wanted {
            self.state.spectrum = norbanner_shell::spectrum::Frame::default();
            for screen in &mut self.screens {
                screen.dirty = true;
            }
            self.mark_desks_dirty();
        }
    }

    /// A while after the last panel closed, the memory they took goes back
    /// to Windows: the pictures Direct2D and the graphics driver keep in
    /// case they are drawn again, and the holes in the heap.
    fn rest(&mut self) {
        let now = Instant::now();
        let open = self.state.overlay.is_some()
            || self.state.confirm_power.is_some()
            || self.screens.iter().any(|s| {
                s.launcher.wanted || s.dashboard.wanted || s.session.wanted || s.animating(now)
            });
        if open {
            self.rest_at = Some(now + REST_AFTER);
        } else if self.rest_at.is_some_and(|at| now >= at) {
            self.rest_at = None;
            // A video needs what it has.
            if self.live.is_none() {
                self.gpu.rest();
            }
            norbanner_shell::power::release_heap();
        }
    }

    /// Once a second: the clock, battery, resources and the config file.
    fn second(&mut self) {
        self.timer_tick(Instant::now());
        // Media progress changes at one-second precision in the dashboard.
        // Invalidate only that page on its visible tick; the renderer does
        // not need an animation frame for every playing track.
        let now = Instant::now();
        let media_visible = self.screens.iter().any(|screen| {
            screen.dashboard.wanted
                && matches!(
                    screen.dash_state.page,
                    crate::modules::dashboard::Page::Dashboard
                )
        });
        let media_advancing = media_visible
            && self
                .state
                .media
                .as_ref()
                .and_then(|track| track.timeline)
                .is_some_and(|timeline| timeline.advancing(now));
        if media_advancing {
            for screen in &mut self.screens {
                if screen.dashboard.wanted
                    && screen.dash_state.page == crate::modules::dashboard::Page::Dashboard
                {
                    screen.dirty = true;
                }
            }
        }
        // The gallery's pictures go once the launcher has closed.
        if self.launcher.gallery.is_some()
            && !self
                .screens
                .iter()
                .any(|s| s.launcher.wanted || s.launcher.progress(now) > 0.0)
        {
            self.launcher.clear();
            self.launcher.refresh(&self.state.apps, &self.config);
        }
        self.rest();
        self.keep_spectrum();
        // The volume mixer's list, kept fresh (it paces itself).
        self.mixer_tick();
        // The open Wi-Fi panel looks again now and then.
        let wifi_open = self.screens.iter().any(|s| s.wifi.wanted);
        if wifi_open
            && !self.state.wifi.scanning
            && self.state.wifi.joining.is_none()
            && self
                .wifi_scanned
                .is_none_or(|at| at.elapsed() > Duration::from_secs(15))
        {
            self.wifi_work(|| None);
        }
        // The open Bluetooth panel looks at the paired devices now and then.
        let bluetooth_open = self.screens.iter().any(|s| s.bluetooth.wanted);
        if bluetooth_open
            && !self.state.bt_panel.searching
            && self.state.bt_panel.busy.is_none()
            && self
                .bluetooth_looked
                .is_none_or(|at| at.elapsed() > Duration::from_secs(20))
        {
            self.bluetooth_work(|| None, false);
        }
        // The weather summary in the open dashboard, and the bar's weather
        // item, look the weather up on their own (the location lookup and
        // Open-Meteo see this machine's address).
        let dashboard_shown = self.screens.iter().any(|s| s.dashboard.wanted);
        if (dashboard_shown || self.bar_shows_weather()) && self.weather_stale() {
            self.weather_work();
        }
        let clock = Clock::now();
        // Some changes (a slideshow, Spotlight) may not announce themselves.
        if clock.second.is_multiple_of(10) {
            self.wallpaper_changed(false);
        }
        let show_seconds = self.config.bar.clock.show_seconds;
        let minute_changed =
            clock.minute != self.state.clock.minute || clock.day != self.state.clock.day;
        if minute_changed {
            self.mark_all_dirty();
        } else if show_seconds {
            for screen in &mut self.screens {
                screen.dirty = true;
            }
        }
        self.state.clock = clock;
        self.desk_second(minute_changed);
        let battery = system::battery();
        if battery != self.state.battery {
            if let (Some(before), Some(after)) = (self.state.battery, battery)
                && before.charging != after.charging
            {
                self.state.plug = Some((after.charging, Instant::now()));
            }
            self.state.battery = battery;
            self.mark_all_dirty();
        }
        let resources_visible = self.screens.iter().any(|screen| {
            screen.dashboard.wanted
                && matches!(
                    screen.dash_state.page,
                    crate::modules::dashboard::Page::Dashboard
                )
        });
        if resources_visible {
            let usage = self.sampler.sample();
            if usage != self.state.usage {
                self.state.usage = usage;
                for screen in &mut self.screens {
                    if screen.dashboard.wanted
                        && matches!(
                            screen.dash_state.page,
                            crate::modules::dashboard::Page::Dashboard
                        )
                    {
                        screen.dirty = true;
                    }
                }
            }
        }
        // A window taken to another monitor by its program or by a key.
        if self.state.bars_differ(&self.config)
            && self.window_monitors() != self.state.window_monitors
        {
            self.refresh_desktops();
        }
        // A release of the Windows key the hook missed (the lock screen).
        if self.state.app_numbers && !hotkeys::win_held() {
            self.show_app_numbers(false);
        }
        self.refresh_keyboard();
        // Hand edits to shell.json apply live.
        let stamp = std::fs::metadata(&self.config_path)
            .and_then(|m| m.modified())
            .ok();
        if stamp != self.config_stamp {
            self.config_stamp = stamp;
            self.reload_config();
        }
        if self.config.general.replace_taskbar && taskbar::needs_visibility_repair() {
            taskbar::take_over();
        }
        if let Some(host) = &self.tray_host {
            host.keep_first();
        }
        if clock.second == 0 {
            self.remind_update();
            self.maybe_check_for_update();
        }
        if self
            .update_done
            .is_some_and(|since| since.elapsed() >= UPDATE_DONE_SHOWN)
        {
            self.perform(Action::DismissUpdate);
        }
        // Cheap (one monitor query each): a dropped reservation is put
        // back within a second, before maximized windows stay under the bar.
        self.repair_reservation();
        // Full-screen state also changes without a foreground change
        // (a video going full screen).
        let now = Instant::now();
        for screen in &mut self.screens {
            let fullscreen = tracker::foreground_is_fullscreen(screen.rect);
            screen.set_fullscreen(fullscreen, self.config.appearance.anim(), now);
        }
    }

    fn poll_pointer(&mut self) {
        let mut point = POINT::default();
        // SAFETY: Out-pointer is a valid local.
        if unsafe { GetCursorPos(&mut point) }.is_err() {
            return;
        }
        for i in 0..self.screens.len() {
            let s = &self.screens[i];
            let inside = point.x >= s.rect.left
                && point.x < s.rect.right
                && point.y >= s.rect.top
                && point.y < s.rect.bottom;
            let logical = inside.then(|| s.to_logical(point.x - s.rect.left, point.y - s.rect.top));
            // A slider let go where its release never reached us (the
            // capture taken by another window) is not held any more: it
            // would keep the control centre open.
            if self.screens[i].drag.is_some() && !mouse_button_held() {
                self.screens[i].drag = None;
            }
            self.pointer_moved(i, logical);
        }
    }

    fn pointer_moved(&mut self, index: usize, pointer: Option<(f32, f32)>) {
        let screen = &mut self.screens[index];
        let previous_hit = screen
            .pointer
            .and_then(|(x, y)| screen.hit_at(x, y, |_| true).map(|h| h.rect));
        let hit = pointer.and_then(|(x, y)| screen.hit_at(x, y, |_| true).map(|h| h.rect));
        if previous_hit != hit {
            screen.dirty = true;
        }
        screen.pointer = pointer;
        screen.update_transparency(pointer);
        self.hover(Instant::now());
    }

    /// Opens and closes the drawers that follow the pointer.
    fn hover(&mut self, now: Instant) {
        // The power confirmation covers the shell: nothing opens behind it.
        if self.state.confirm_power.is_some() {
            return;
        }
        let config = &self.config;
        let scale = config.appearance.anim();
        let rounding = config.border.rounding;
        let mut wanted_previews: Option<Vec<isize>> = None;
        let mut wanted_tray = false;
        let mut wanted_session = false;
        let mut wanted_dwell = false;
        let mut wanted_keyboard = false;
        // While something is carried over the bar only the folders open, to
        // take it.
        let carrying = self.desk_icon_drag.as_ref().is_some_and(|d| d.moved);
        for screen in &mut self.screens {
            let t = Tokens::for_scale(config, screen.scale);
            let full_bar = bar::width(t.bar_inner, config.border.thickness, t.padding.small);
            let pointer = screen.pointer;
            let bar_edge = Edge::from(config.bar.side);
            let p = screen.placements;
            if screen.is_fullscreen {
                continue;
            }
            // Dashboard: the edge it opens from, and the drawer itself.
            if config.dashboard.enabled && config.dashboard.show_on_hover {
                let edge = Edge::from(config.dashboard.side);
                let open = p.dashboard_open;
                let open_len = match edge {
                    Edge::Top | Edge::Bottom => open.h,
                    Edge::Left | Edge::Right => open.w,
                };
                let clip_len = match edge {
                    Edge::Top | Edge::Bottom => p.dashboard.clip.h,
                    Edge::Left | Edge::Right => p.dashboard.clip.w,
                };
                let shown = if screen.dashboard.wanted {
                    clip_len.max(open_len * 0.5)
                } else {
                    0.0
                };
                // Not over an open launcher: the two would collide. Only the
                // top edge knows whether another monitor shares it.
                let shared = matches!(edge, Edge::Top) && screen.top_shared;
                let reachable = (screen.dashboard.wanted || !shared) && !screen.launcher.wanted;
                // The strip hugs the drawer's own edge of the hole, so it
                // stays outside the bar when they share a side.
                let inside = reachable
                    && pointer.is_some_and(|(x, y)| match edge {
                        Edge::Top => {
                            x >= open.x - rounding
                                && x <= open.right() + rounding
                                && y < open.y.max(3.0) + shown
                        }
                        Edge::Bottom => {
                            x >= open.x - rounding
                                && x <= open.right() + rounding
                                && y > open.bottom() - shown
                        }
                        Edge::Left => {
                            y >= open.y - rounding
                                && y <= open.bottom() + rounding
                                && x < open.x.max(3.0) + shown
                        }
                        Edge::Right => {
                            y >= open.y - rounding
                                && y <= open.bottom() + rounding
                                && x > open.right() - shown
                        }
                    });
                if screen.dashboard_pinned {
                    if inside {
                        screen.dashboard_pinned = false;
                    }
                } else if inside != screen.dashboard.wanted {
                    screen.dashboard.set(inside, scale, now);
                    if !inside {
                        screen
                            .dash_state
                            .select(crate::modules::dashboard::Page::Dashboard, now);
                    }
                    screen.dirty = true;
                }
            }
            // OSD: the screen edge beside it, the drawer itself, or a recent
            // volume change.
            if config.osd.enabled {
                let (w, _) = p.size;
                let open = p.osd_open;
                let shown = if screen.osd.wanted { open.w } else { 0.0 };
                let on_left = crate::screen::indicator_edge(config.bar.side) == Edge::Left;
                let shared = if on_left {
                    screen.left_shared
                } else {
                    screen.right_shared
                };
                let depth = p.border.max(3.0) + shown;
                // With the mixer out, its bubble counts as part of the OSD.
                let mix = p.mixer_open;
                let mixing = screen.mixer.wanted;
                let mut hovered = pointer.is_some_and(|(x, y)| {
                    let at_edge = if on_left { x < depth } else { x > w - depth };
                    let at_mixer = if on_left {
                        x <= mix.right() + 8.0
                    } else {
                        x >= mix.x - 8.0
                    };
                    (at_edge && y >= open.y && y <= open.bottom())
                        || (mixing && at_mixer && y >= mix.y - 8.0 && y <= mix.bottom() + 8.0)
                });
                // Only resting at the edge counts, not crossing it to another
                // monitor or reaching for a window's scroll bar; and never
                // with a button held, dragging that scroll bar.
                if hovered && !screen.osd.wanted && mouse_button_held() {
                    hovered = false;
                }
                let dwell = if shared { EDGE_DWELL } else { OSD_DWELL };
                if hovered && !screen.osd.wanted {
                    let since = *screen.osd_dwell.get_or_insert_with(|| {
                        wanted_dwell = true;
                        now
                    });
                    hovered = now.duration_since(since) >= dwell;
                } else {
                    screen.osd_dwell = None;
                }
                let timed = screen.osd_state.until.is_some_and(|until| now < until);
                let dragging = screen.drag.is_some() && screen.osd.wanted;
                let want = hovered || timed || dragging;
                if want != screen.osd.wanted {
                    screen.osd.set(want, scale, now);
                    screen.dirty = true;
                }
                if !want && mixing {
                    screen.mixer.set(false, scale, now);
                    screen.dirty = true;
                }
            }
            // Update bubble: out while a newer version waits.
            let want = self.state.update.is_some();
            if want != screen.update.wanted {
                screen.update.set(want, scale, now);
                screen.dirty = true;
            }
            // The bar's own thing under the pointer. An open bubble reaches
            // back over the bar, for the pointer to cross to it; resting on
            // something else there means that thing's bubble instead.
            let spot = pointer.and_then(|(x, y)| {
                let on =
                    |r: Option<norbanner_core::geom::Rect>| r.is_some_and(|r| r.contains(x, y));
                let bar = &screen.bar_state;
                if on(bar.tray) {
                    Some(BarSpot::Tray)
                } else if on(bar.power) {
                    Some(BarSpot::Power)
                } else if bar
                    .app_tiles
                    .iter()
                    .any(|(r, app)| r.contains(x, y) && !app.windows.is_empty())
                {
                    Some(BarSpot::App)
                } else if bar.folder_tiles.iter().any(|(r, _)| r.contains(x, y)) {
                    Some(BarSpot::Folder)
                } else {
                    None
                }
            });
            let free_for = |own: BarSpot| spot.is_none_or(|s| s == own);
            // The control centre that a click keeps open, or with one of its
            // sliders held, stays: nothing opens over it.
            let centre_stays =
                screen.session.wanted && (screen.session_pinned || screen.drag.is_some());
            // The keyboard languages stay while the pointer is over them (or
            // their indicator), and a moment longer.
            if screen.keyboard.wanted {
                let button = screen.bar_state.keyboard;
                let over = pointer.is_some_and(|(x, y)| {
                    p.keyboard.content.contains(x, y) || button.is_some_and(|r| r.contains(x, y))
                });
                if over {
                    let until = now + KEYBOARD_LEFT;
                    if screen.keyboard_until.is_none_or(|at| at < until) {
                        screen.keyboard_until = Some(until);
                    }
                    wanted_keyboard = true;
                } else if screen.keyboard_until.is_none_or(|at| now >= at) {
                    screen.keyboard.set(false, scale, now);
                    screen.keyboard_until = None;
                    screen.dirty = true;
                }
            }
            // Background apps bubble: over the tray button or the bubble.
            {
                let button = screen.bar_state.tray;
                let bubble = p.tray.content;
                let over_button =
                    button.is_some_and(|r| pointer.is_some_and(|(x, y)| r.contains(x, y)));
                let over_bubble = screen.tray.wanted
                    && free_for(BarSpot::Tray)
                    && bubble_reached(pointer, bubble, button, bar_edge);
                // Not over a panel that is open (Wi-Fi, Bluetooth, battery,
                // the launcher): it would cover it, and the pointer moving
                // over the panel would keep it out.
                let panel_open = screen.wifi.wanted
                    || screen.bluetooth.wanted
                    || screen.battery.wanted
                    || screen.keyboard.wanted
                    || screen.launcher.wanted
                    || centre_stays;
                let want = (over_button || over_bubble) && !panel_open && !carrying;
                if want != screen.tray.wanted {
                    screen.tray.set(want, scale, now);
                    screen.dirty = true;
                    if want {
                        wanted_tray = true;
                    }
                }
            }
            // Session bubble: over the power button or the bubble, unless a
            // click or a shortcut opened it (then it stays).
            if config.session.enabled && !screen.session_pinned {
                let bubble = p.session.content;
                let over_button = screen
                    .bar_state
                    .power
                    .is_some_and(|r| pointer.is_some_and(|(x, y)| r.contains(x, y)));
                let over_bubble = screen.session.wanted
                    && free_for(BarSpot::Power)
                    && bubble_reached(pointer, bubble, screen.bar_state.power, bar_edge);
                // Not over another open panel (Wi-Fi, Bluetooth, the mixer,
                // the launcher): the two would draw over each other.
                let busy = screen.wifi.wanted
                    || screen.bluetooth.wanted
                    || screen.mixer.wanted
                    || screen.keyboard.wanted
                    || screen.launcher.wanted;
                // Held by one of its sliders, wherever the pointer goes.
                let held = screen.session.wanted && screen.drag.is_some();
                // Closed by a click: not again until the pointer has left.
                if !over_button {
                    screen.session_dismissed = false;
                }
                let want =
                    !busy && !screen.session_dismissed && (over_button || over_bubble || held);
                if want != screen.session.wanted {
                    wanted_session |= want;
                    screen.session.set(want, scale, now);
                    screen.dirty = true;
                }
            }
            // The panels a click opens beside the bar: nothing covers them.
            let panel_open = screen.wifi.wanted
                || screen.bluetooth.wanted
                || screen.battery.wanted
                || screen.keyboard.wanted
                || centre_stays;
            // Windows panel: over an app tile (which one it lists follows
            // the pointer), or over the panel itself.
            {
                let tile = pointer.and_then(|(x, y)| {
                    screen
                        .bar_state
                        .app_tiles
                        .iter()
                        // A pinned app with no window has nothing to list.
                        .find(|(rect, app)| rect.contains(x, y) && !app.windows.is_empty())
                        .cloned()
                });
                let panel = p.windows.content;
                let over_panel = screen.windows.wanted
                    && free_for(BarSpot::App)
                    && bubble_reached(
                        pointer,
                        panel,
                        screen.window_app.as_ref().map(|(r, _)| *r),
                        bar_edge,
                    );
                if let Some((rect, app)) = &tile {
                    let changed = screen
                        .window_app
                        .as_ref()
                        .is_none_or(|(_, shown)| shown.app_id != app.app_id);
                    if changed {
                        screen.window_app = Some((*rect, app.clone()));
                        screen.dirty = true;
                        wanted_previews = Some(app.windows.clone());
                    }
                }
                let want = (tile.is_some() || over_panel) && !panel_open && !carrying;
                if want != screen.windows.wanted {
                    screen.windows.set(want, scale, now);
                    screen.dirty = true;
                    // Fresh pictures each time the panel opens.
                    if want && wanted_previews.is_none() {
                        wanted_previews = screen
                            .window_app
                            .as_ref()
                            .map(|(_, app)| app.windows.clone());
                    }
                }
            }
            // App folder bubble: over a folder's tile (which one follows the
            // pointer), or over the bubble itself.
            {
                let tile = pointer.and_then(|(x, y)| {
                    screen
                        .bar_state
                        .folder_tiles
                        .iter()
                        .find(|(r, _)| r.contains(x, y))
                        .copied()
                });
                let anchor = screen.bar_state.folder_open.and_then(|k| {
                    screen
                        .bar_state
                        .folder_tiles
                        .iter()
                        .find(|(_, n)| *n == k)
                        .map(|(r, _)| *r)
                });
                // The last hidden app closed, or there is room again.
                let gone = screen.bar_state.folder_open == Some(crate::modules::bar::MORE)
                    && screen.bar_state.hidden.is_empty();
                let over_bubble = !gone
                    && screen.folder.wanted
                    && free_for(BarSpot::Folder)
                    && bubble_reached(pointer, p.folder.content, anchor, bar_edge);
                if let Some((_, k)) = tile
                    && screen.bar_state.folder_open != Some(k)
                {
                    screen.bar_state.folder_open = Some(k);
                    screen.dirty = true;
                }
                let want =
                    (tile.is_some() || over_bubble) && !panel_open && !screen.launcher.wanted;
                if want != screen.folder.wanted {
                    screen.folder.set(want, scale, now);
                    screen.dirty = true;
                }
            }
            // From one bubble to the next: the old one gives way at once.
            if crate::modules::hand_over(
                &mut [
                    &mut screen.tray,
                    &mut screen.session,
                    &mut screen.windows,
                    &mut screen.folder,
                ],
                panel_open,
                scale,
                now,
            ) {
                screen.dirty = true;
            }
            // A non-persistent bar slides out on hover, only where this
            // screen shows the bar at all.
            if screen.show_bar && !config.bar.persistent && config.bar.show_on_hover {
                let reach = if screen.bar_hovered {
                    full_bar
                } else {
                    config.border.thickness.max(3.0)
                };
                let hovered = pointer.is_some_and(|(x, y)| {
                    let (w, h) = screen.logical_size();
                    match config.bar.side {
                        Side::Left => x < reach,
                        Side::Right => x > w - reach,
                        Side::Top => y < reach,
                        Side::Bottom => y > h - reach,
                    }
                });
                if hovered != screen.bar_hovered {
                    screen.bar_hovered = hovered;
                    screen.dirty = true;
                }
            } else if screen.bar_hovered {
                screen.bar_hovered = false;
                screen.dirty = true;
            }
        }
        if wanted_keyboard {
            self.keyboard_timer(KEYBOARD_LEFT);
        }
        if wanted_dwell {
            // SAFETY: One-shot timer on our window.
            unsafe {
                SetTimer(
                    Some(self.control),
                    TIMER_DWELL,
                    EDGE_DWELL.as_millis() as u32 + 20,
                    None,
                );
            }
        }
        if let Some(windows) = wanted_previews {
            self.request_previews(windows);
        }
        if wanted_tray {
            self.request_tray();
        }
        if wanted_session {
            self.session.focused = None;
            self.control_centre_opened();
        }
    }

    // ---- frames ----------------------------------------------------------

    /// Draws every screen that changed. Returns whether another frame is
    /// needed right away (something is animating).
    /// The graphics driver restarted (an update, a heavy app, a card that
    /// stopped answering): nothing can be drawn with the old device, so the
    /// guard is asked for a fresh shell.
    fn check_gpu(&mut self) {
        if self.gpu_lost || self.quit || !self.gpu.is_lost() {
            return;
        }
        norbanner_shell::log::line("the graphics card was lost; starting again");
        match crate::guard::request_restart(std::process::id()) {
            Ok(()) => self.gpu_lost = true,
            Err(error) => norbanner_shell::log::line(&format!("no restart: {error:#}")),
        }
        self.quit = true;
    }

    pub fn render(&mut self) -> bool {
        let now = Instant::now();
        let media_dashboard_visible = self.screens.iter().any(|s| {
            s.dashboard.wanted
                && matches!(
                    s.dash_state.page,
                    crate::modules::dashboard::Page::Dashboard
                )
        });
        // The lyrics follow the song's position too.
        let lyrics_on = self.config.dashboard.lyrics && self.state.media.is_some();
        // The desktop's music and lyrics widgets follow the position too.
        let progress = media_dashboard_visible
            || lyrics_on
            || (self.state.media.is_some() && (self.desk_shows_media() || self.lyrics_wanted()));
        if progress != self.media_progress {
            self.media_progress = progress;
            if let Some(media) = &self.media {
                media.show_progress(progress);
            }
        }
        // The island shows on the bare desktop only (no app in front, so it
        // never sits over work), and gives way to the dashboard, which
        // opens over the same spot.
        let anim_scale = self.config.appearance.anim();
        let on_desktop = self.state.active.is_none();
        let line_moving = self
            .state
            .lyrics
            .as_ref()
            .is_some_and(|view| crate::modules::lyrics::moving(view, anim_scale, now));
        for screen in &mut self.screens {
            let want = lyrics_on && on_desktop && !screen.dashboard.wanted && !screen.is_fullscreen;
            if want != screen.lyrics.wanted {
                screen.lyrics.set(want, anim_scale, now);
                screen.dirty = true;
            }
            if line_moving && screen.lyrics.wanted {
                screen.dirty = true;
            }
        }
        self.drip_tick(now);
        self.draw_desks(now);
        self.keep_desk_animating(now);
        let mut animating = false;
        let mut lost = false;
        for screen in &mut self.screens {
            let moving = screen.animating(now);
            if !(screen.dirty || screen.tick || moving) {
                continue;
            }
            let tokens = Tokens::for_scale(&self.config, screen.scale);
            if let Err(error) = screen.draw(
                &self.gpu,
                &self.config,
                &tokens,
                &self.theme.palette,
                &self.state,
                &self.launcher,
                &self.session,
                now,
            ) {
                norbanner_shell::log::line(&format!("could not draw: {error:#}"));
                lost |= self.gpu.is_lost();
            }
            animating |= screen.animating(now);
        }
        self.follow_panels();
        if lost {
            self.check_gpu();
        }
        // A line slides in for a moment; then nothing until the next one.
        let island = self.screens.iter().any(|s| s.lyrics.wanted);
        animating |= line_moving && island;
        // The wave moves at its own low rate, only while a song plays.
        let wave = island && self.state.media.as_ref().is_some_and(|t| t.playing);
        if wave != self.wave_running {
            self.wave_running = wave;
            // SAFETY: Starts or stops a timer on our own window.
            unsafe {
                if wave {
                    SetTimer(
                        Some(self.control),
                        TIMER_WAVE,
                        crate::modules::lyrics::frame(&self.config.dashboard.lyrics_animation)
                            .max(
                                if self.config.appearance.performance()
                                    == norbanner_config::Performance::Max
                                {
                                    Duration::from_millis(100)
                                } else {
                                    Duration::ZERO
                                },
                            )
                            .as_millis() as u32,
                        None,
                    );
                } else {
                    let _ = KillTimer(Some(self.control), TIMER_WAVE);
                }
            }
        }
        // The intro or the Game Over: every screen, every frame, until it
        // ends; then the session action it was waiting for.
        let confirming = self.state.confirm_power.is_some();
        if let Some(overlay) = self.state.overlay {
            if overlay.done(now) {
                match self.after_overlay.take() {
                    Some(action) => {
                        if let Err(error) = shell_session::run_with_window(action, self.control) {
                            norbanner_shell::log::line(&format!("session action failed: {error}"));
                            self.state.overlay = None;
                        }
                    }
                    // A shutdown stays black briefly while Windows acts, or
                    // restores the screens if Windows refuses it.
                    None if matches!(
                        overlay,
                        crate::modules::overlay::Overlay::Bye(_, farewell)
                            if farewell != crate::modules::overlay::Farewell::Sleep
                    ) && overlay.elapsed(now) < overlay.length() + 20.0 => {}
                    None => self.state.overlay = None,
                }
            }
            for screen in &mut self.screens {
                screen.covered = self.state.overlay.is_some() || confirming;
                screen.dirty = true;
            }
            // Enter and Space press PLAY only while Star Play waits and no
            // power confirmation covers it.
            crate::hotkeys::set_star_play(
                !confirming && self.state.overlay.is_some_and(|o| o.waiting(now)),
            );
            animating |= self.state.overlay.is_some();
        }
        // The power confirmation keeps every screen covered and redrawing
        // while it shows: its scrim, fade and hovered buttons.
        if confirming {
            for screen in &mut self.screens {
                screen.covered = true;
                screen.dirty = true;
            }
            animating = true;
        }
        // Neither the intro/Game Over nor the confirmation shows: the screens
        // own only their frame and hits again.
        if self.state.overlay.is_none() && !confirming {
            for screen in &mut self.screens {
                screen.covered = false;
            }
        }
        // The window panel's player: its bars move with the song.
        if self.state.media.as_ref().is_some_and(|t| t.playing) {
            for screen in &mut self.screens {
                if screen.windows.wanted {
                    screen.dirty = true;
                    animating = true;
                }
            }
        }
        // The microphone test: only while the mixer shows it.
        if self.mic_test.is_some() && !self.screens.iter().any(|s| s.mixer.wanted) {
            self.mic_test = None;
            self.state.mic_level = None;
        }
        if let Some(test) = &self.mic_test {
            self.state.mic_level = Some(test.level());
            for screen in &mut self.screens {
                if screen.mixer.wanted {
                    screen.dirty = true;
                    animating = true;
                }
            }
        }
        animating
    }

    /// Runs the quick timer only while something needs it, so an idle shell
    /// sleeps in its message loop until something happens: the pointer poll
    /// while the mouse has just moved or something on the screens moves on
    /// its own.
    pub fn keep_polling(&mut self) {
        let now = Instant::now();
        let launcher = self.screens.iter().any(|s| s.launcher.wanted);
        let poll = NO_RAW_MOUSE.load(Ordering::Relaxed)
            || now.duration_since(self.pointer_seen) < POINTER_LINGER
            || self.spectrum.is_some()
            || self.screens.iter().any(|screen| {
                screen.dashboard.wanted
                    && !screen.is_fullscreen
                    && screen.dash_state.page == crate::modules::dashboard::Page::Dashboard
            })
            || self.state.plug.is_some_and(|(_, at)| {
                at.elapsed() < crate::modules::battery::PLUG_SHOWN + Duration::from_millis(150)
            })
            || self.state.notice.is_some()
            || self.state.confirm_power.is_some()
            || self.state.wifi.scanning
            || self.state.wifi.joining.is_some()
            || self.state.bt_panel.searching
            || self.state.bt_panel.busy.is_some()
            || launcher
            // The control centre that the pointer opened: it closes as soon
            // as the pointer leaves, however it leaves.
            || self
                .screens
                .iter()
                .any(|s| s.session.wanted && !s.session_pinned)
            || self
                .screens
                .iter()
                .any(|s| s.drag.is_some() || s.pressed.is_some())
            || self.desks.iter().any(|d| d.drag.is_some());
        if poll == self.poll_running {
            return;
        }
        self.poll_running = poll;
        // SAFETY: Starts or stops a timer on our own window.
        unsafe {
            if poll {
                SetTimer(Some(self.control), TIMER_POLL, 33, None);
            } else {
                let _ = KillTimer(Some(self.control), TIMER_POLL);
            }
        }
    }

    pub fn wants_frame(&self) -> bool {
        let now = Instant::now();
        self.screens
            .iter()
            .any(|s| s.dirty || s.tick || s.animating(now))
            || self.desk_wants_frame()
    }
}

fn is_windows_arrow(vk: u16, win: bool) -> bool {
    win && matches!(vk, 0x25..=0x28)
}

impl Drop for App {
    fn drop(&mut self) {
        for hook in self.win_hooks.drain(..) {
            // SAFETY: Removes hooks installed in `install_win_events`.
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
        self.screens.clear();
        // Windows' volume and brightness indicator, visible again.
        crate::flyouts::restore();
        // Windows' desktop icons, if Norbanner's desktop hid them.
        crate::desktop::hide_windows_icons(false);
        // Work area first: giving the taskbar back then lets Explorer
        // reserve the taskbar's strip itself.
        workarea::restore_all();
        if self.return_to_windows {
            // Windows' own taskbar back whatever the settings, then File
            // Explorer restarted so it is the desktop again, fresh.
            taskbar::give_back();
            restart_explorer();
        } else if self.config.general.replace_taskbar {
            taskbar::give_back_on_exit();
        }
        // SAFETY: Ends the message loop if it is still running.
        unsafe { PostQuitMessage(0) };
    }
}

/// Asks a yes/no question in Windows' own dialog. "No" is the answer of a
/// stray Enter.
fn confirm(title: &str, body: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW,
    };
    let (title, body) = (HSTRING::from(title), HSTRING::from(body));
    // SAFETY: The strings outlive the modal dialog.
    unsafe {
        MessageBoxW(
            None,
            &body,
            &title,
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION | MB_TOPMOST | MB_SETFOREGROUND,
        ) == IDYES
    }
}

/// Ends File Explorer and starts it again: with no other shell running,
/// the new one becomes the desktop and taskbar.
fn restart_explorer() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("taskkill.exe")
        .args(["/f", "/im", "explorer.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    if let Err(error) = std::process::Command::new("explorer.exe").spawn() {
        norbanner_shell::log::line(&format!("could not start File Explorer again: {error}"));
    }
}

/// Wakes the main loop from a worker that sent its work.
/// Asks Windows to tell the control window of every mouse movement, even
/// while another app has the focus (raw input, no hook: nothing slows the
/// mouse down). The pointer is looked at only when it moves.
fn listen_to_mouse(control: HWND) {
    use windows::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RegisterRawInputDevices};
    let device = RAWINPUTDEVICE {
        usUsagePage: 0x01, // Generic desktop
        usUsage: 0x02,     // Mouse
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: control,
    };
    // SAFETY: One valid device description for the call.
    let registered =
        unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) };
    if let Err(error) = registered {
        // Without it the pointer poll would never run: keep it always on.
        norbanner_shell::log::line(&format!("raw mouse input: {error}"));
        NO_RAW_MOUSE.store(true, Ordering::Relaxed);
    }
}

fn wake(control: isize) {
    // SAFETY: Posting to a possibly destroyed window is harmless.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(HWND(control as *mut _)),
            WM_WORKER,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_on_its_way_is_not_started_twice() {
        let now = Instant::now();
        let last = ("brave".to_string(), now);
        assert!(starting(Some(&last), "brave", now + Duration::from_secs(1)));
        assert!(!starting(
            Some(&last),
            "store",
            now + Duration::from_secs(1)
        ));
        assert!(!starting(Some(&last), "brave", now + APP_KEY_STARTING));
        assert!(!starting(None, "brave", now));
    }

    #[test]
    fn win_arrows_are_left_to_windows() {
        assert!(is_windows_arrow(0x25, true));
        assert!(is_windows_arrow(0x26, true));
        assert!(is_windows_arrow(0x27, true));
        assert!(is_windows_arrow(0x28, true));
        assert!(!is_windows_arrow(0x25, false));
        assert!(!is_windows_arrow(0x41, true));
    }

    #[test]
    fn only_path_backed_apps_can_run_as_admin() {
        assert!(can_run_as_admin(
            r"shell:AppsFolder\C:\Program Files\App\app.exe"
        ));
        assert!(!can_run_as_admin(
            r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        ));
    }

    #[test]
    fn players_match_their_apps() {
        // Programs by their file name, with or without ".exe".
        assert!(plays_from(
            r"c:\users\a\appdata\roaming\spotify\spotify.exe",
            "Spotify.exe"
        ));
        assert!(plays_from(
            r"c:\program files\google\chrome\application\chrome.exe",
            "Chrome"
        ));
        assert!(!plays_from(r"c:\windows\explorer.exe", "Chrome"));
        // A Store app's window known by its program's path (the version
        // between its name and publisher).
        assert!(plays_from(
            r"c:\program files\windowsapps\spotifyab.spotifymusic_1.255.505.0_x64__zpdnekdrzrea0\spotify.exe",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"
        ));
        // Browsers and their web apps, either way round.
        assert!(plays_from(r"shell:AppsFolder\Brave._crx_abc", "Brave"));
        assert!(plays_from(
            r"c:\program files\bravesoftware\brave-browser\application\brave.exe",
            "Brave._crx_abc"
        ));
        // Store apps by their package.
        assert!(plays_from(
            r"shell:AppsFolder\SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"
        ));
        assert!(!plays_from(
            r"shell:AppsFolder\Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"
        ));
    }

    #[test]
    fn knows_its_commands() {
        assert!(is_known_command("drawers toggle launcher"));
        assert!(is_known_command("launcher toggle"));
        assert!(is_known_command("scheme variant vibrant"));
        assert!(is_known_command("wallpaper set C:\\walls\\a b.jpg"));
        assert!(!is_known_command("rm -rf"));
        assert!(is_known_command("drawers close"));
        assert!(is_known_command("osd show"));
        assert!(is_known_command("update available 0.1.36"));
        assert!(!is_known_command("update available"));
        assert!(!is_known_command(""));
    }

    #[test]
    fn validates_drawer_commands() {
        assert!(is_known_command("drawers toggle launcher"));
        assert!(is_known_command("drawers open wifi"));
        assert!(is_known_command("drawers close bluetooth"));
        assert!(is_known_command("drawers toggle battery"));
        assert!(is_known_command("battery toggle"));
        assert!(is_known_command("launcher toggle"));
        assert!(!is_known_command("drawers toggle"));
        assert!(!is_known_command("drawers toggle unknown"));
        assert!(!is_known_command("drawers toggle launcher extra"));
        assert!(!is_known_command("drawers toggle unknown extra"));
    }

    #[test]
    fn battery_clicks_only_close_outside_the_popout() {
        let content = norbanner_core::geom::Rect::new(100.0, 100.0, 200.0, 200.0);
        assert!(!battery_click_outside(content, (150.0, 150.0), None));
        assert!(battery_click_outside(content, (50.0, 50.0), None));
        assert!(!battery_click_outside(
            content,
            (50.0, 50.0),
            Some(&Action::ToggleBattery)
        ));
    }

    #[test]
    fn rejects_stale_wallpaper_results() {
        assert!(wallpaper_result_is_current(7, 7));
        assert!(!wallpaper_result_is_current(7, 6));
    }

    #[test]
    fn the_update_check_survives_a_restart() {
        let check = UpdateCheck {
            last: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
            dismissed: Some("0.1.36".into()),
            pending: Some("0.1.70".into()),
            snoozed: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_003_600)),
        };
        // A file written by an older version (two lines) still reads.
        assert_eq!(UpdateCheck::parse("1800000000\n0.1.36\n").pending, None);
        assert!(newer("0.1.65", "0.1.64"));
        assert!(newer("0.2.0", "0.1.99"));
        assert!(!newer("0.1.64", "0.1.64"));
        assert!(!newer("0.1.9", "0.1.10"));
        assert_eq!(UpdateCheck::parse(&check.text()), check);
        // Nothing saved yet, or a damaged file: look now, nothing closed.
        assert_eq!(UpdateCheck::parse(""), UpdateCheck::default());
        assert_eq!(UpdateCheck::parse("garbage"), UpdateCheck::default());
    }

    #[test]
    fn the_update_check_comes_once_a_day() {
        let last = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let check = UpdateCheck {
            last: Some(last),
            ..UpdateCheck::default()
        };
        assert!(UpdateCheck::default().due(last));
        assert!(!check.due(last + Duration::from_secs(60 * 60)));
        assert!(check.due(last + UPDATE_EVERY));
        // A clock set back does not hold the next look off.
        assert!(check.due(last - Duration::from_secs(60)));
    }
}
