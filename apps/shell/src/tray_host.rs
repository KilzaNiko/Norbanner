//! The notification area's icons, received the way a taskbar receives them,
//! so the background apps bubble can press them.
//!
//! An app shows a tray icon with `Shell_NotifyIcon`, which sends a
//! `WM_COPYDATA` to the first window of class `Shell_TrayWnd`. The shell
//! keeps a hidden window of that class in front of Explorer's, as other
//! taskbars do: it notes each icon (its window, id, callback message and
//! version) and passes every message on to Explorer, so Windows' own tray
//! keeps working and takes over again when the shell exits. Knowing the
//! callback, the bubble sends an app the same clicks Explorer would.
//!
//! Without this, an app whose window only opens from its tray icon (a
//! sound card's control panel inside `rundll32.exe`) could not be opened
//! at all: starting its program again does nothing.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use norbanner_shell::taskbar;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        System::{
            DataExchange::COPYDATASTRUCT,
            LibraryLoader::GetModuleHandleW,
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        UI::{
            Shell::{SHAllocShared, SHFreeShared, SHLockShared, SHUnlockShared},
            WindowsAndMessaging::{
                AllowSetForegroundWindow, CopyIcon, CreateWindowExW, DefWindowProcW, DestroyIcon,
                DestroyWindow, FindWindowW, GetCursorPos, GetWindowThreadProcessId, HICON,
                HWND_BROADCAST, HWND_TOPMOST, IsWindow, RegisterClassW, RegisterWindowMessageW,
                SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SendMessageTimeoutW,
                SendNotifyMessageW, SetWindowPos, WM_COMMAND, WM_CONTEXTMENU, WM_COPYDATA,
                WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP,
                WM_USER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
    core::{GUID, PWSTR, w},
};

/// `dwData` of an `SHAppBarMessage` `WM_COPYDATA` message.
const APPBAR_DATA: usize = 0;
/// `dwData` of a `Shell_NotifyIcon` message.
const TRAY_DATA: usize = 1;
/// What starts a `Shell_NotifyIcon` message's data.
const SIGNATURE: u32 = 0x3475_3423;
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;
const NIF_STATE: u32 = 0x08;
const NIF_GUID: u32 = 0x20;
const NIS_HIDDEN: u32 = 0x01;
/// From `NOTIFYICON_VERSION_4` on, callbacks carry the icon's id in the
/// high word and the anchor point in `wParam`.
const VERSION_4: u32 = 4;
/// A click or Enter on a version 4 icon.
const NIN_SELECT: u32 = WM_USER;

/// `NOTIFYICONDATAW` as it travels between processes: handles are 32 bits.
#[repr(C)]
#[derive(Clone, Copy)]
struct IconData {
    size: u32,
    hwnd: u32,
    id: u32,
    flags: u32,
    callback: u32,
    icon: u32,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: GUID,
    balloon_icon: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TrayData {
    signature: u32,
    message: u32,
    icon: IconData,
}

/// An icon in the notification area.
struct Icon {
    hwnd: isize,
    id: u32,
    guid: Option<GUID>,
    callback: u32,
    version: u32,
    hidden: bool,
    /// Our copy of its picture (destroyed with it).
    picture: isize,
    pid: u32,
    /// The program that shows it.
    path: String,
}

impl Icon {
    fn is(&self, data: &IconData) -> bool {
        match (self.guid, guid_of(data)) {
            (Some(mine), Some(theirs)) => mine == theirs,
            _ => self.hwnd == data.hwnd as isize && self.id == data.id,
        }
    }

    fn release(&mut self) {
        if self.picture != 0 {
            // SAFETY: Our own copy of the icon.
            unsafe {
                let _ = DestroyIcon(HICON(self.picture as *mut _));
            }
            self.picture = 0;
        }
    }
}

static ICONS: Mutex<Vec<Icon>> = Mutex::new(Vec::new());
/// Our hidden `Shell_TrayWnd` handle once started, or 0.
static HOST: AtomicU64 = AtomicU64::new(0);
/// When the shell last asked apps to show their icons again (ms since the
/// epoch): that `TaskbarCreated` is its own, not Explorer restarting.
static ANNOUNCED: AtomicU64 = AtomicU64::new(0);

/// Whether the tray host is the first `Shell_TrayWnd`, so other programs'
/// `SHAppBarMessage` calls reach it (and `appbar::note_message` sees them).
pub fn tracking_reliable() -> bool {
    let host = HOST.load(Ordering::Relaxed);
    // SAFETY: Read-only lookup of the first window of that class.
    host != 0
        && unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }
            .ok()
            .is_some_and(|first| first.0 as usize as u64 == host)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

fn guid_of(data: &IconData) -> Option<GUID> {
    (data.flags & NIF_GUID != 0 && data.guid != GUID::zeroed()).then_some(data.guid)
}

fn program_of(pid: u32) -> String {
    // SAFETY: Queries another process's image name with a limited handle,
    // closed before returning; the buffer has the size passed.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &raw mut len,
        )
        .is_ok();
        let _ = CloseHandle(process);
        if ok {
            String::from_utf16_lossy(&buffer[..len as usize])
        } else {
            String::new()
        }
    }
}

/// Reads a `Shell_NotifyIcon` message out of `bytes`; data from older
/// Windows is shorter, and what it lacks reads as zero.
fn parse(bytes: &[u8]) -> Option<TrayData> {
    if bytes.len() < 8 + 24 {
        return None;
    }
    let mut data = TrayData {
        signature: 0,
        message: 0,
        icon: IconData {
            size: 0,
            hwnd: 0,
            id: 0,
            flags: 0,
            callback: 0,
            icon: 0,
            tip: [0; 128],
            state: 0,
            state_mask: 0,
            info: [0; 256],
            version: 0,
            info_title: [0; 64],
            info_flags: 0,
            guid: GUID::zeroed(),
            balloon_icon: 0,
        },
    };
    let len = bytes.len().min(size_of::<TrayData>());
    // SAFETY: Copies at most the struct's size into a plain-data struct
    // whose every bit pattern is valid.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), (&raw mut data).cast::<u8>(), len);
    }
    (data.signature == SIGNATURE).then_some(data)
}

/// Applies one `Shell_NotifyIcon` message; returns whether it succeeded.
fn apply(data: &TrayData) -> bool {
    let Ok(mut icons) = ICONS.lock() else {
        return false;
    };
    let nid = &data.icon;
    match data.message {
        NIM_ADD => {
            if let Some(i) = icons.iter().position(|icon| icon.is(nid)) {
                let mut old = icons.remove(i);
                old.release();
            }
            icons.push(new_icon(nid));
            true
        }
        NIM_MODIFY => match icons.iter_mut().find(|icon| icon.is(nid)) {
            Some(icon) => {
                modify(icon, nid);
                true
            }
            // An icon added before the shell started: most apps update
            // theirs now and then, and a change that names its callback
            // tells all the shell needs.
            None if nid.flags & NIF_MESSAGE != 0 && nid.hwnd != 0 => {
                icons.push(new_icon(nid));
                false
            }
            None => false,
        },
        NIM_DELETE => match icons.iter().position(|icon| icon.is(nid)) {
            Some(i) => {
                icons.remove(i).release();
                true
            }
            None => false,
        },
        NIM_SETVERSION => icons
            .iter_mut()
            .find(|icon| icon.is(nid))
            .map(|icon| icon.version = nid.version)
            .is_some(),
        // NIM_SETFOCUS and anything newer: nothing to keep.
        _ => true,
    }
}

fn new_icon(nid: &IconData) -> Icon {
    let mut pid = 0;
    // SAFETY: Read-only query on the app's window.
    unsafe {
        GetWindowThreadProcessId(HWND(nid.hwnd as isize as *mut _), Some(&raw mut pid));
    }
    let mut icon = Icon {
        hwnd: nid.hwnd as isize,
        id: nid.id,
        guid: guid_of(nid),
        callback: 0,
        version: 0,
        hidden: false,
        picture: 0,
        pid,
        path: program_of(pid),
    };
    modify(&mut icon, nid);
    icon
}

fn modify(icon: &mut Icon, nid: &IconData) {
    if nid.flags & NIF_MESSAGE != 0 {
        icon.callback = nid.callback;
    }
    if nid.flags & NIF_ICON != 0 {
        icon.release();
        if nid.icon != 0 {
            // SAFETY: Icons are shared between processes of a session;
            // the copy is ours to destroy.
            icon.picture = unsafe { CopyIcon(HICON(nid.icon as isize as *mut _)) }
                .map_or(0, |copy| copy.0 as isize);
        }
    }
    if nid.flags & NIF_STATE != 0 && nid.state_mask & NIS_HIDDEN != 0 {
        icon.hidden = nid.state & NIS_HIDDEN != 0;
    }
    // The tooltip is not needed: the bubble names apps from the registry.
    let _ = NIF_TIP;
}

/// `APPBARDATA` as `SHAppBarMessage` packs it over `WM_COPYDATA` (`hWnd` is 32 bits).
#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarData64 {
    cb_size: u32,
    hwnd: u32,
    callback: u32,
    edge: u32,
    rc: RECT,
    lparam: usize,
}

/// `APPBARMSGDATAV3` sent by 64-bit `SHAppBarMessage` (`cbData == 64`).
#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarMsgData64 {
    abd: AppBarData64,
    message: u32,
    _pad0: u32,
    shared_memory: usize,
    source_pid: u32,
    _pad1: u32,
}

/// `APPBARDATA` as a 32-bit caller packs it over `WM_COPYDATA`.
#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarData32 {
    cb_size: u32,
    hwnd: u32,
    callback: u32,
    edge: u32,
    rc: RECT,
    lparam: u32,
}

/// `APPBARMSGDATA` sent by 32-bit `SHAppBarMessage` (`cbData == 48`).
#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarMsgData32 {
    abd: AppBarData32,
    message: u32,
    shared_memory: u32,
    source_pid: u32,
}

/// Copies `size` bytes from `src` (in `src_pid`) into a fresh shared-memory
/// block in `dst_pid`.
fn clone_shared_into(src: HANDLE, src_pid: u32, size: u32, dst_pid: u32) -> Option<HANDLE> {
    // SAFETY: `src` is a shared-memory handle valid in `src_pid`; unlocked before returning.
    unsafe {
        let ptr = SHLockShared(src, src_pid);
        if ptr.is_null() {
            return None;
        }
        let cloned = SHAllocShared(Some(ptr), size, dst_pid);
        let _ = SHUnlockShared(ptr);
        (!cloned.is_invalid()).then_some(cloned)
    }
}

/// Copies `size` bytes back from `src` (in `src_pid`) to `dst` (in `dst_pid`).
fn copy_shared_back(src: HANDLE, src_pid: u32, dst: HANDLE, dst_pid: u32, size: u32) {
    // SAFETY: Both handles belong to their stated processes and hold at least `size` bytes.
    unsafe {
        let src_ptr = SHLockShared(src, src_pid);
        let dst_ptr = SHLockShared(dst, dst_pid);
        if !src_ptr.is_null() && !dst_ptr.is_null() {
            std::ptr::copy_nonoverlapping(
                src_ptr.cast::<u8>(),
                dst_ptr.cast::<u8>(),
                size as usize,
            );
        }
        if !dst_ptr.is_null() {
            let _ = SHUnlockShared(dst_ptr);
        }
        if !src_ptr.is_null() {
            let _ = SHUnlockShared(src_ptr);
        }
    }
}

/// Sends `message` to `target` with a timeout so a hung taskbar never stalls the shell.
fn forward_raw(target: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let mut result = 0usize;
    // SAFETY: For WM_COPYDATA `lparam` points to the data being handled,
    // which Windows copies again for Explorer; other forwarded messages
    // carry plain numbers.
    let sent = unsafe {
        SendMessageTimeoutW(
            target,
            message,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG,
            2000,
            Some(&raw mut result),
        )
    };
    (sent.0 != 0).then_some(LRESULT(result as isize))
}

/// Sends `message` on to Explorer's taskbar; its answer, if it gave one.
fn forward(message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let explorer = taskbar::explorer_tray()?;
    forward_raw(explorer, message, wparam, lparam)
}

/// Re-homes `SHAppBarMessage`'s shared memory from the host's process into
/// Explorer's process before forwarding, then copies Explorer's reply back.
///
/// `SHAppBarMessage` allocates `hSharedMemory` in the process of whichever
/// `Shell_TrayWnd` it found first (this host), whereas Explorer expects the
/// handle to live in its own process (`dwSourceProcessId`); forwarding the raw
/// handle caused `ABM_QUERYPOS`/`ABM_SETPOS` to fail silently.
fn forward_appbar_shared(
    explorer: HWND,
    explorer_pid: u32,
    wparam: WPARAM,
    orig_mem: usize,
    orig_pid: u32,
    abd_size: u32,
    build_copy: impl FnOnce(usize) -> COPYDATASTRUCT,
) -> Option<LRESULT> {
    if orig_mem == 0 {
        let copy = build_copy(0);
        return forward_raw(
            explorer,
            WM_COPYDATA,
            wparam,
            LPARAM(std::ptr::from_ref(&copy) as isize),
        );
    }
    let orig_handle = HANDLE(orig_mem as *mut _);
    let new_handle = clone_shared_into(orig_handle, orig_pid, abd_size, explorer_pid)?;
    let copy = build_copy(new_handle.0 as usize);
    let answer = forward_raw(
        explorer,
        WM_COPYDATA,
        wparam,
        LPARAM(std::ptr::from_ref(&copy) as isize),
    );
    copy_shared_back(new_handle, explorer_pid, orig_handle, orig_pid, abd_size);
    // SAFETY: `new_handle` was created in `explorer_pid` by `clone_shared_into`.
    unsafe {
        let _ = SHFreeShared(new_handle, explorer_pid);
    }
    answer
}

fn forward_appbar(wparam: WPARAM, copy: &COPYDATASTRUCT) -> Option<LRESULT> {
    let explorer = taskbar::explorer_tray()?;
    let mut explorer_pid = 0u32;
    // SAFETY: Read-only query on Explorer's taskbar window.
    unsafe {
        GetWindowThreadProcessId(explorer, Some(&raw mut explorer_pid));
    }
    let fallback = || {
        forward_raw(
            explorer,
            WM_COPYDATA,
            wparam,
            LPARAM(std::ptr::from_ref(copy) as isize),
        )
    };
    if explorer_pid == 0 || copy.lpData.is_null() {
        return fallback();
    }
    let size = copy.cbData as usize;
    if size == size_of::<AppBarMsgData64>() {
        // SAFETY: `copy.cbData` equals `size_of::<AppBarMsgData64>()`.
        let mut msg = unsafe { std::ptr::read_unaligned(copy.lpData.cast::<AppBarMsgData64>()) };
        norbanner_shell::appbar::note_message(
            msg.message,
            msg.abd.hwnd as usize,
            msg.abd.edge,
            msg.abd.rc,
        );
        let answer = forward_appbar_shared(
            explorer,
            explorer_pid,
            wparam,
            msg.shared_memory,
            msg.source_pid,
            size_of::<AppBarData64>() as u32,
            |new_mem| {
                msg.shared_memory = new_mem;
                msg.source_pid = explorer_pid;
                COPYDATASTRUCT {
                    dwData: APPBAR_DATA,
                    cbData: size_of::<AppBarMsgData64>() as u32,
                    lpData: (&raw mut msg).cast(),
                }
            },
        );
        return answer.or_else(fallback);
    }
    if size == size_of::<AppBarMsgData32>() {
        // SAFETY: `copy.cbData` equals `size_of::<AppBarMsgData32>()`.
        let mut msg = unsafe { std::ptr::read_unaligned(copy.lpData.cast::<AppBarMsgData32>()) };
        norbanner_shell::appbar::note_message(
            msg.message,
            msg.abd.hwnd as usize,
            msg.abd.edge,
            msg.abd.rc,
        );
        let answer = forward_appbar_shared(
            explorer,
            explorer_pid,
            wparam,
            msg.shared_memory as usize,
            msg.source_pid,
            size_of::<AppBarData32>() as u32,
            |new_mem| {
                msg.shared_memory = new_mem as u32;
                msg.source_pid = explorer_pid;
                COPYDATASTRUCT {
                    dwData: APPBAR_DATA,
                    cbData: size_of::<AppBarMsgData32>() as u32,
                    lpData: (&raw mut msg).cast(),
                }
            },
        );
        return answer.or_else(fallback);
    }
    fallback()
}

unsafe extern "system" fn host_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            // SAFETY: For WM_COPYDATA, lparam points to a COPYDATASTRUCT
            // valid while the message is handled.
            let copy = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() };
            if let Some(copy) = copy.filter(|copy| copy.dwData == APPBAR_DATA) {
                return forward_appbar(wparam, copy).unwrap_or(LRESULT(0));
            }
            let ours = copy
                .filter(|copy| copy.dwData == TRAY_DATA)
                .and_then(|copy| {
                    if copy.lpData.is_null() {
                        return None;
                    }
                    // SAFETY: As above; `cbData` bytes at `lpData`.
                    let bytes = unsafe {
                        std::slice::from_raw_parts(copy.lpData.cast::<u8>(), copy.cbData as usize)
                    };
                    parse(bytes).map(|data| apply(&data))
                });
            let explorer = forward(msg, wparam, lparam);
            match ours {
                // An icon message: it worked if it worked here or there.
                Some(ok) => LRESULT(isize::from(ok || explorer.is_some_and(|r| r.0 != 0))),
                // Icon queries and anything else: Explorer's answer.
                None => explorer.unwrap_or(LRESULT(0)),
            }
        }
        // Commands some programs send the taskbar (minimize all…).
        m if m == WM_COMMAND || (WM_USER..0x8000).contains(&m) => {
            forward(msg, wparam, lparam).unwrap_or(LRESULT(0))
        }
        // SAFETY: Default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// The hidden `Shell_TrayWnd` receiving the icons.
pub struct TrayHost {
    hwnd: HWND,
}

impl TrayHost {
    /// Starts receiving tray icons and asks every app to show its icons
    /// again, so they reach the shell too.
    pub fn start() -> Option<Self> {
        // SAFETY: Registers our class and creates a hidden, never-shown
        // popup on this thread, destroyed in Drop.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None).ok()?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: instance.into(),
                lpszClassName: w!("Shell_TrayWnd"),
                ..Default::default()
            };
            RegisterClassW(&raw const class);
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("Shell_TrayWnd"),
                taskbar::HOST_TITLE,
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
            .ok()?
        };
        HOST.store(hwnd.0 as usize as u64, Ordering::Relaxed);
        let host = Self { hwnd };
        host.keep_first();
        host.announce();
        Some(host)
    }

    /// Keeps the host ahead of Explorer's taskbar, where apps look first,
    /// and forgets icons whose app has gone. Cheap: call it every second.
    pub fn keep_first(&self) {
        // SAFETY: Z-order of our own hidden window; read-only lookups.
        unsafe {
            if FindWindowW(w!("Shell_TrayWnd"), None).ok() != Some(self.hwnd) {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
        if let Ok(mut icons) = ICONS.lock() {
            icons.retain_mut(|icon| {
                // SAFETY: Read-only check of the app's window.
                let alive = unsafe { IsWindow(Some(HWND(icon.hwnd as *mut _))) }.as_bool();
                if !alive {
                    icon.release();
                }
                alive
            });
        }
    }

    /// Asks every app to show its tray icons again (`TaskbarCreated`), as
    /// Explorer does when it starts.
    pub fn announce(&self) {
        ANNOUNCED.store(now_ms(), Ordering::Relaxed);
        // SAFETY: Posts a registered message without data.
        unsafe {
            let message = RegisterWindowMessageW(w!("TaskbarCreated"));
            let _ = SendNotifyMessageW(HWND_BROADCAST, message, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        HOST.store(0, Ordering::Relaxed);
        // SAFETY: Destroys our own window; apps then reach Explorer again.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        if let Ok(mut icons) = ICONS.lock() {
            for mut icon in icons.drain(..) {
                icon.release();
            }
        }
    }
}

/// Whether a `TaskbarCreated` now is the shell's own (see [`TrayHost::announce`]).
pub fn announced_recently() -> bool {
    now_ms().saturating_sub(ANNOUNCED.load(Ordering::Relaxed))
        < Duration::from_secs(3).as_millis() as u64
}

/// What a click on an app in the bubble does to its tray icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// A double click: what opens most tray apps' windows.
    Open,
    /// A right click: the app's own menu.
    Menu,
}

/// Whether the program at `path` has a tray icon the shell can press.
pub fn has_icon(path: &str) -> bool {
    ICONS.lock().is_ok_and(|icons| {
        icons
            .iter()
            .any(|icon| !icon.hidden && icon.callback != 0 && icon.path.eq_ignore_ascii_case(path))
    })
}

/// Presses the tray icon of the program at `path` as Explorer would;
/// returns false when it has none the shell knows.
pub fn click(path: &str, click: Click) -> bool {
    let Ok(icons) = ICONS.lock() else {
        return false;
    };
    let Some(icon) = icons
        .iter()
        .find(|icon| !icon.hidden && icon.callback != 0 && icon.path.eq_ignore_ascii_case(path))
    else {
        return false;
    };
    let hwnd = HWND(icon.hwnd as *mut _);
    let mut point = POINT::default();
    // SAFETY: Out-pointer is a valid local; lets the app take the
    // foreground for the window or menu it opens.
    unsafe {
        let _ = GetCursorPos(&raw mut point);
        let _ = AllowSetForegroundWindow(icon.pid);
    }
    let v4 = icon.version >= VERSION_4;
    let anchor = ((point.y as u16 as usize) << 16) | point.x as u16 as usize;
    let send = |event: u32| {
        let (wparam, lparam) = if v4 {
            (
                anchor,
                ((icon.id as usize & 0xFFFF) << 16) | (event as usize & 0xFFFF),
            )
        } else {
            (icon.id as usize, event as usize)
        };
        // SAFETY: Posts the app's own callback message to its window, as
        // Explorer does, without waiting for it.
        unsafe {
            let _ =
                SendNotifyMessageW(hwnd, icon.callback, WPARAM(wparam), LPARAM(lparam as isize));
        }
    };
    match click {
        Click::Open => {
            send(WM_LBUTTONDOWN);
            send(WM_LBUTTONUP);
            if v4 {
                send(NIN_SELECT);
            }
            send(WM_LBUTTONDBLCLK);
            send(WM_LBUTTONUP);
        }
        Click::Menu => {
            send(WM_RBUTTONDOWN);
            send(WM_RBUTTONUP);
            if v4 {
                send(WM_CONTEXTMENU);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use anyhow::Context;

    use super::*;

    fn message(kind: u32, flags: u32, version: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        for value in [SIGNATURE, kind, 956, 0x1234, 7, flags, 0x8000 + 5, 0] {
            bytes.extend_from_slice(&u32::to_le_bytes(value));
        }
        // Tip (128 chars), state, mask, info (256), then the version.
        bytes.resize(8 + 24 + 256 + 8 + 512, 0);
        bytes.extend_from_slice(&version.to_le_bytes());
        bytes
    }

    #[test]
    fn reads_shell_notify_icon_data_even_when_short() -> anyhow::Result<()> {
        let data = parse(&message(NIM_ADD, NIF_MESSAGE, 4)).context("valid")?;
        assert_eq!(data.message, NIM_ADD);
        assert_eq!(data.icon.hwnd, 0x1234);
        assert_eq!(data.icon.id, 7);
        assert_eq!(data.icon.callback, 0x8005);
        assert_eq!(data.icon.version, 4);
        // Windows 2000's shorter structure: what it lacks is zero.
        let short = message(NIM_MODIFY, NIF_TIP, 4)[..8 + 152].to_vec();
        let data = parse(&short).context("valid short")?;
        assert_eq!(data.icon.version, 0);
        // Not a Shell_NotifyIcon message.
        let mut wrong = message(NIM_ADD, 0, 0);
        wrong[0] = 0;
        assert!(parse(&wrong).is_none());
        assert!(parse(&[0; 16]).is_none());
        Ok(())
    }

    #[test]
    fn icons_are_added_changed_and_removed() -> anyhow::Result<()> {
        let add = parse(&message(NIM_ADD, NIF_MESSAGE, 0)).context("add")?;
        assert!(apply(&add));
        let version = parse(&message(NIM_SETVERSION, 0, 4)).context("version")?;
        assert!(apply(&version));
        {
            let icons = ICONS.lock().map_err(|_| anyhow::anyhow!("poisoned"))?;
            let icon = icons
                .iter()
                .find(|icon| icon.is(&add.icon))
                .context("added")?;
            assert_eq!((icon.callback, icon.version), (0x8005, 4));
        }
        let delete = parse(&message(NIM_DELETE, 0, 0)).context("delete")?;
        assert!(apply(&delete));
        assert!(!apply(&delete));
        // Added before the shell started: a change naming its callback
        // makes it known (still a failure for the app, as for Explorer).
        let change = parse(&message(NIM_MODIFY, NIF_MESSAGE, 0)).context("modify")?;
        assert!(!apply(&change));
        assert!(apply(&change));
        assert!(apply(&delete));
        Ok(())
    }

    #[test]
    fn appbar_msg_layouts_match_shell32_wire_format() {
        assert_eq!(size_of::<AppBarData32>(), 36);
        assert_eq!(size_of::<AppBarMsgData32>(), 48);
        assert_eq!(size_of::<AppBarData64>(), 40);
        assert_eq!(size_of::<AppBarMsgData64>(), 64);
    }

    #[test]
    fn appbar_shared_memory_round_trips_updated_rect() -> anyhow::Result<()> {
        let pid = std::process::id();
        let initial = AppBarData64 {
            cb_size: size_of::<AppBarData64>() as u32,
            hwnd: 0x1234,
            callback: 0x801E,
            edge: 0,
            rc: RECT {
                left: 0,
                top: 0,
                right: 66,
                bottom: 720,
            },
            lparam: 0,
        };
        let size = size_of::<AppBarData64>() as u32;
        // SAFETY: Valid local struct of `size` bytes allocated for our own PID.
        let orig = unsafe { SHAllocShared(Some((&raw const initial).cast()), size, pid) };
        anyhow::ensure!(!orig.is_invalid(), "SHAllocShared failed");
        let cloned = clone_shared_into(orig, pid, size, pid).context("clone_shared_into")?;
        // Simulate Explorer trimming the returned rectangle inside the cloned block.
        unsafe {
            let ptr = SHLockShared(cloned, pid).cast::<AppBarData64>();
            anyhow::ensure!(!ptr.is_null(), "SHLockShared(cloned) failed");
            (*ptr).rc.top = 13;
            (*ptr).rc.bottom = 707;
            let _ = SHUnlockShared(ptr.cast());
        }
        copy_shared_back(cloned, pid, orig, pid, size);
        // SAFETY: Reading back from `orig` after `copy_shared_back`, then freeing both.
        let updated = unsafe {
            let ptr = SHLockShared(orig, pid).cast::<AppBarData64>();
            anyhow::ensure!(!ptr.is_null(), "SHLockShared(orig) failed");
            let copy = *ptr;
            let _ = SHUnlockShared(ptr.cast());
            let _ = SHFreeShared(cloned, pid);
            let _ = SHFreeShared(orig, pid);
            copy
        };
        assert_eq!(updated.rc.top, 13);
        assert_eq!(updated.rc.bottom, 707);
        Ok(())
    }
}
