//! What the shell shows about the system, gathered from the services and
//! refreshed when they report a change. Drawing only reads this.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use norbanner_shell::{
    apps::App,
    desktops::Desktops,
    icons::IconImage,
    status::{Network, Volume},
    sysinfo::Usage,
    system::Battery,
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, SYSTEMTIME, WPARAM},
        Globalization::{GetDateFormatEx, GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
            SystemInformation::GetLocalTime,
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::{HSTRING, PCWSTR},
};

use crate::media::Track;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    /// 0 = Sunday.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Clock {
    pub fn now() -> Self {
        Self::now_ms().0
    }

    /// Now, and the milliseconds into its second (for what moves within a
    /// second, as a flip clock's cards).
    pub fn now_ms() -> (Self, u32) {
        // SAFETY: Read-only.
        let t = unsafe { GetLocalTime() };
        (
            Self {
                year: i32::from(t.wYear),
                month: u32::from(t.wMonth),
                day: u32::from(t.wDay),
                weekday: u32::from(t.wDayOfWeek),
                hour: u32::from(t.wHour),
                minute: u32::from(t.wMinute),
                second: u32::from(t.wSecond),
            },
            u32::from(t.wMilliseconds),
        )
    }

    pub fn hour_text(&self, twelve: bool) -> String {
        let hour = if twelve {
            match self.hour % 12 {
                0 => 12,
                h => h,
            }
        } else {
            self.hour
        };
        format!("{hour:02}")
    }
}

/// Formats a date with a Windows date picture ("dddd", "d MMMM", "MMMM yyyy")
/// in the user's locale.
pub fn format_date(year: i32, month: u32, day: u32, picture: &str) -> String {
    let date = SYSTEMTIME {
        wYear: year as u16,
        wMonth: month as u16,
        wDay: day as u16,
        wDayOfWeek: norbanner_core::calendar::weekday(year, month, day) as u16,
        ..Default::default()
    };
    let mut buffer = [0u16; 128];
    // SAFETY: The buffer and picture live for the call.
    let len = unsafe {
        GetDateFormatEx(
            None,
            Default::default(),
            Some(&date),
            &HSTRING::from(picture),
            Some(&mut buffer),
            None,
        )
    };
    String::from_utf16_lossy(&buffer[..(len - 1).max(0) as usize])
}

/// The user's first day of the week, 0 = Sunday.
pub fn first_weekday() -> u32 {
    let mut buffer = [0u16; 4];
    // SAFETY: The buffer is valid for its length.
    let len = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buffer)) };
    if len <= 1 {
        return 1;
    }
    // Windows: 0 = Monday … 6 = Sunday.
    let windows_day = u32::from(buffer[0].saturating_sub(u16::from(b'0'))).min(6);
    (windows_day + 1) % 7
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveWindow {
    pub hwnd: isize,
    pub title: String,
    pub app_id: String,
}

/// An app with windows on one virtual desktop.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopApp {
    pub app_id: String,
    pub windows: Vec<isize>,
    /// Its windows on other monitors, when the bar shows only its own.
    pub elsewhere: Vec<isize>,
    /// Pinned to the bar: it shows with no window too.
    pub pinned: bool,
}

impl DesktopApp {
    /// What a click on it does: its windows forward (those of another
    /// monitor when it has none here), or opens it.
    #[must_use]
    pub fn action(&self, desktop: usize) -> crate::actions::Action {
        let windows = if self.windows.is_empty() {
            &self.elsewhere
        } else {
            &self.windows
        };
        if windows.is_empty() {
            crate::actions::Action::Launch(self.app_id.clone())
        } else {
            crate::actions::Action::ActivateApp {
                desktop,
                windows: windows.clone(),
            }
        }
    }
}

/// The apps a bar shows on `monitor`: those with a window on it, and the
/// pinned ones. A window whose monitor is not known shows on every bar.
fn on_monitor(
    apps: &[DesktopApp],
    monitors: &HashMap<isize, isize>,
    monitor: isize,
) -> Vec<DesktopApp> {
    apps.iter()
        .filter_map(|app| {
            let (windows, elsewhere): (Vec<isize>, Vec<isize>) = app
                .windows
                .iter()
                .partition(|hwnd| monitors.get(hwnd).is_none_or(|&m| m == monitor));
            (app.pinned || !windows.is_empty()).then(|| DesktopApp {
                app_id: app.app_id.clone(),
                windows,
                elsewhere,
                pinned: app.pinned,
            })
        })
        .collect()
}

/// The keyboard layouts the user can change between.
#[derive(Default)]
pub struct KeyboardView {
    pub layouts: Vec<norbanner_shell::keyboard::Layout>,
    /// The handle of the one the window in front uses.
    pub current: isize,
}

impl KeyboardView {
    /// What the bar shows; nothing with a single layout, as there is no
    /// choice to show.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        if self.layouts.len() < 2 {
            return None;
        }
        self.layouts
            .iter()
            .find(|l| l.handle == self.current)
            .or(self.layouts.first())
            .map(|l| l.code.as_str())
    }

    /// The one of the installed layouts an app using `layout` types with:
    /// some report the same keyboard under another country (Mexico for the
    /// Latin American one).
    #[must_use]
    pub fn installed(&self, layout: isize) -> isize {
        let has = |same: &dyn Fn(isize) -> bool| {
            self.layouts
                .iter()
                .map(|l| l.handle)
                .find(|&handle| same(handle))
        };
        has(&|h| h == layout)
            .or_else(|| has(&|h| h as u32 >> 16 == layout as u32 >> 16))
            // The same language: the low ten bits.
            .or_else(|| has(&|h| h as u32 & 0x3FF == layout as u32 & 0x3FF))
            .unwrap_or(layout)
    }

    /// The layout `by` places from the current one, going around.
    #[must_use]
    pub fn step(&self, by: i32) -> Option<isize> {
        let n = self.layouts.len() as i32;
        if n < 2 {
            return None;
        }
        let at = self.layouts.iter().position(|l| l.handle == self.current);
        let next = at.map_or(0, |at| (at as i32 + by).rem_euclid(n));
        self.layouts.get(next as usize).map(|l| l.handle)
    }
}

/// The control centre's timer, running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Countdown {
    pub ends: Instant,
    /// How long it was asked for, with the minutes added since.
    pub total: Duration,
}

/// Everything the modules draw.
#[derive(Default)]
pub struct SystemState {
    pub clock: Clock,
    pub volume: Option<Volume>,
    pub network: Option<Network>,
    pub bluetooth: Option<bool>,
    pub battery: Option<Battery>,
    /// The charger was just plugged in (`true`) or out, and when: the
    /// battery's short animation and notice. Only real changes set it.
    pub plug: Option<(bool, Instant)>,
    pub timer: Option<Countdown>,
    /// The timer ended: when, and how many minutes it was.
    pub timer_done: Option<(Instant, u64)>,
    pub weather: WeatherView,
    pub caps_lock: bool,
    pub num_lock: bool,
    /// The keyboard layouts installed, and the one in use.
    pub keyboard: KeyboardView,
    pub desktops: Desktops,
    /// App ids of the windows on each desktop, in `desktops.list` order.
    pub desktop_apps: Vec<Vec<DesktopApp>>,
    /// The monitor each app window is on (`HMONITOR`).
    pub window_monitors: HashMap<isize, isize>,
    /// The monitors and the number Windows gives each, in that order.
    pub monitors: Vec<(isize, u32)>,
    /// The Windows key is held: the bar's apps show their numbers.
    pub app_numbers: bool,
    /// The only monitor whose bar shows them; `None` for every bar.
    pub numbers_on: Option<isize>,
    pub active: Option<ActiveWindow>,
    pub media: Option<Track>,
    /// Apps running in the background with a tray icon, for the bubble.
    pub tray: Vec<TrayEntry>,
    /// Apps with sound on the default speakers, for the mixer.
    pub mixer: Vec<MixerEntry>,
    /// The speakers and microphones, for the mixer (default first).
    pub outputs: Vec<norbanner_shell::audio_devices::Device>,
    pub inputs: Vec<norbanner_shell::audio_devices::Device>,
    /// The microphone's level while the mixer's test runs.
    pub mic_level: Option<f32>,
    /// The liquid the drip music widgets leave on the desktop.
    pub drip: crate::modules::drip::Liquid,
    /// Every kept note, also those no widget shows.
    pub notes: crate::notes::Notes,
    /// The files kept at hand in the dashboard.
    pub shelf: crate::shelf::Shelf,
    /// The intro or the Game Over, while one fills the screens.
    pub overlay: Option<crate::modules::overlay::Overlay>,
    /// A shut down or restart waiting for the user to confirm it in-shell.
    pub confirm_power: Option<crate::modules::confirm::Confirm>,
    /// The Wi-Fi panel.
    pub wifi: WifiView,
    /// The Bluetooth panel.
    pub bt_panel: BluetoothView,
    /// Pictures of windows for the windows panel: the image cache key and
    /// the picture, per window handle.
    pub previews: HashMap<isize, (u64, Arc<IconImage>)>,
    /// The playing song's synced lyrics, while the lyrics island is on.
    pub lyrics: Option<LyricsView>,
    pub usage: Usage,
    pub user_name: String,
    pub avatar: Option<Arc<IconImage>>,
    pub logo: Option<Arc<IconImage>>,
    /// The wallpaper, small and blurred, for frosted panels; the number
    /// changes with each new one (the image cache key).
    pub backdrop: Option<(u32, Arc<IconImage>)>,
    /// The wallpaper at the screen's size, for Norbanner's own desktop; the
    /// number changes with each new one.
    pub wallpaper: Option<(u32, Arc<IconImage>)>,
    /// The one it took the place of, while it fades in over it.
    pub wallpaper_before: Option<(u32, Arc<IconImage>, Instant)>,
    /// What stands out in that wallpaper, for the depth clock, with the
    /// wallpaper's number; none when nothing does.
    pub subject: Option<(u32, Option<Arc<norbanner_shell::subject::Subject>>)>,
    /// The playing song's cover as a soft wash of colour, for the music
    /// widgets' backgrounds: the cover's identity and the wash.
    pub ambient: Option<(usize, Arc<IconImage>)>,
    /// The playing song's cover's liveliest colour: the drip, the audio
    /// visualizer and the neon frame take it.
    pub cover_color: Option<norbanner_theme::Color>,
    /// The sound playing, analysed, while something shows it (an audio
    /// visualizer or the neon frame).
    pub spectrum: norbanner_shell::spectrum::Frame,
    /// Claude Code's tokens, for the desktop's Claude widget.
    pub claude: Option<norbanner_shell::claude_usage::Usage>,
    pub apps: Arc<Vec<App>>,
    pub icons: Icons,
    /// Brightness per HMONITOR, 0–1, for screens that support DDC/CI.
    pub brightness: HashMap<isize, f32>,
    pub started: Option<Instant>,
    /// A newer Norbanner on GitHub (its version), until the user opens
    /// Settings to install it or closes the bubble.
    pub update: Option<String>,
    /// Wallpaper Engine shows one: its (moving) wallpaper has priority and shows
    /// through Norbanner's desktop.
    pub engine: bool,
    /// The animated wallpaper (a GIF, a video) has a frame on the desktop:
    /// the still one is not drawn under it.
    pub live: bool,
    /// What was just done, or why it could not be.
    pub notice: Option<crate::modules::notice::Notice>,
    /// How that update is going.
    pub update_status: crate::modules::update::UpdateStatus,
}

#[derive(Default)]
pub struct WeatherView {
    pub report: Option<crate::weather::Report>,
    pub loading: bool,
    pub error: Option<String>,
    /// When `report` was fetched, to look again once it is stale.
    pub fetched: Option<Instant>,
}

/// The Bluetooth panel's state.
#[derive(Default)]
pub struct BluetoothView {
    /// The last look: the radio, paired devices and those found nearby.
    pub report: Option<norbanner_shell::bluetooth::Report>,
    /// Looking for devices nearby.
    pub searching: bool,
    /// The device whose row is open.
    pub selected: Option<String>,
    /// The device being paired, unpaired, connected or disconnected.
    pub busy: Option<String>,
    /// What went wrong with a device (its id and the words' key).
    pub problem: Option<(String, &'static str)>,
}

/// The Wi-Fi panel's state.
#[derive(Default)]
pub struct WifiView {
    /// The last scan.
    pub report: Option<norbanner_shell::wifi::Report>,
    pub scanning: bool,
    /// The network whose row is open (its buttons, its password field).
    pub selected: Option<String>,
    /// The open row asks for a password.
    pub asks_password: bool,
    /// What is typed in the password field. It lives only while the panel
    /// is open (it is handed to Windows on connecting); never saved or
    /// logged.
    pub password: String,
    /// The password shows as text instead of dots.
    pub reveal: bool,
    /// The network being joined.
    pub joining: Option<String>,
    /// What went wrong joining the open row.
    pub problem: Option<norbanner_shell::wifi::Outcome>,
}

/// What the panel draws of `WifiView`: the password itself only when it
/// is shown, its length otherwise.
pub struct WifiLight {
    pub joining: Option<String>,
    pub asks_password: bool,
    pub problem: Option<norbanner_shell::wifi::Outcome>,
    pub reveal: bool,
    pub length: usize,
    pub shown: String,
}

impl WifiView {
    #[must_use]
    pub fn light(&self) -> WifiLight {
        WifiLight {
            joining: self.joining.clone(),
            asks_password: self.asks_password,
            problem: self.problem,
            reveal: self.reveal,
            length: self.password.chars().count(),
            shown: if self.reveal {
                self.password.clone()
            } else {
                String::new()
            },
        }
    }
}

/// An app in the volume mixer.
#[derive(Clone, Debug)]
pub struct MixerEntry {
    /// Stable id of the app (from its path), for sliders and clicks.
    pub id: u64,
    /// The program's full path.
    pub path: String,
    pub name: String,
    /// 0–1.
    pub level: f32,
    pub muted: bool,
    /// Whether the app is making sound now.
    pub active: bool,
    /// Image cache key of its icon.
    pub key: u64,
    pub icon: Option<Arc<IconImage>>,
}

/// An app in the background apps bubble.
#[derive(Clone)]
pub struct TrayEntry {
    /// The running program, opened again on a click.
    pub path: String,
    /// Image cache key of its icon.
    pub key: u64,
    pub icon: Option<Arc<IconImage>>,
}

/// The lyrics island's content: the song's lines, the one being sung and
/// the one before it, and when they last changed (for the slide between);
/// how many words of the line are sung (for the colour sweep) and since
/// when; and the user's timing correction for this song.
#[derive(Clone)]
pub struct LyricsView {
    pub lines: Arc<Vec<norbanner_core::lyrics::Line>>,
    pub current: Option<usize>,
    pub previous: Option<usize>,
    pub changed: Instant,
    pub words: usize,
    pub previous_words: usize,
    pub word_changed: Instant,
    /// Milliseconds added to the song's position (scroll on the island).
    pub offset_ms: i32,
    /// When the correction last changed: it shows for a moment.
    pub offset_changed: Option<Instant>,
}

/// What the icon worker sends back: the app id and, if found, its icon
/// and display name.
type Loaded = (String, Option<(IconImage, String)>);

/// App icons, loaded off the UI thread (the shell can take a quarter of a
/// second per app the first time).
#[derive(Default)]
pub struct Icons {
    loaded: RefCell<HashMap<String, Arc<IconImage>>>,
    names: RefCell<HashMap<String, String>>,
    requested: RefCell<HashSet<String>>,
    tx: Option<Sender<String>>,
    rx: Option<Receiver<Loaded>>,
}

/// Message the icon worker posts to the control window when icons arrive.
pub const WM_ICONS: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 40;

impl Icons {
    pub fn start(&mut self, notify: HWND) {
        let (tx, worker_rx) = mpsc::channel::<String>();
        let (worker_tx, rx) = mpsc::channel();
        let notify = notify.0 as isize;
        let cache_dir = norbanner_config::data_dir().join("icons");
        let spawned = thread::Builder::new().name("icons".into()).spawn(move || {
            // SAFETY: Initializes COM for this worker thread only.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let cache = norbanner_shell::icon_cache::IconCache::new(cache_dir);
            while let Ok(id) = worker_rx.recv() {
                let icon = cache.get(&id, 64).ok().map(|mut visual| {
                    norbanner_shell::icons::tidy(&mut visual.icon);
                    (visual.icon, visual.name)
                });
                if worker_tx.send((id, icon)).is_err() {
                    break;
                }
                // SAFETY: Posting to a window handle is safe even if it
                // has been destroyed meanwhile.
                unsafe {
                    let _ =
                        PostMessageW(Some(HWND(notify as *mut _)), WM_ICONS, WPARAM(0), LPARAM(0));
                }
            }
        });
        if spawned.is_ok() {
            self.tx = Some(tx);
            self.rx = Some(rx);
        }
    }

    /// The icon of `app_id`, asking the worker for it the first time.
    pub fn get(&self, app_id: &str) -> Option<Arc<IconImage>> {
        if let Some(icon) = self.loaded.borrow().get(app_id) {
            return Some(icon.clone());
        }
        if self.requested.borrow_mut().insert(app_id.to_string())
            && let Some(tx) = &self.tx
        {
            let _ = tx.send(app_id.to_string());
        }
        None
    }

    /// The app's display name ("Google Chrome"), once its icon was loaded.
    pub fn name(&self, app_id: &str) -> Option<String> {
        let _ = self.get(app_id);
        self.names.borrow().get(app_id).cloned()
    }

    /// Takes in icons the worker finished. Returns whether any arrived.
    pub fn receive(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let mut any = false;
        while let Ok((id, icon)) = rx.try_recv() {
            if let Some((icon, name)) = icon {
                if !name.is_empty() {
                    self.names.borrow_mut().insert(id.clone(), name);
                }
                self.loaded.borrow_mut().insert(id, Arc::new(icon));
                any = true;
            }
        }
        any
    }
}

/// A stable cache key for an image identified by text.
pub fn image_key(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl SystemState {
    /// The apps on each desktop as the bar of `monitor` shows them.
    #[must_use]
    pub fn bar_apps(
        &self,
        config: &norbanner_config::Config,
        monitor: isize,
    ) -> Vec<Vec<DesktopApp>> {
        if !self.bars_differ(config) {
            return self.desktop_apps.clone();
        }
        self.desktop_apps
            .iter()
            .map(|apps| on_monitor(apps, &self.window_monitors, monitor))
            .collect()
    }

    /// Whether each monitor's bar shows its own apps.
    #[must_use]
    pub fn bars_differ(&self, config: &norbanner_config::Config) -> bool {
        config.bar.workspaces.per_monitor && self.monitors.len() > 1
    }

    /// The monitor after `monitor` and its number, going around; `None`
    /// with a single one.
    #[must_use]
    pub fn next_monitor(&self, monitor: isize) -> Option<(isize, u32)> {
        let at = self.monitors.iter().position(|(m, _)| *m == monitor)?;
        (self.monitors.len() > 1).then(|| self.monitors[(at + 1) % self.monitors.len()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_bar_shows_its_monitors_apps() {
        let app = |id: &str, windows: &[isize], pinned| DesktopApp {
            app_id: id.into(),
            windows: windows.to_vec(),
            pinned,
            ..Default::default()
        };
        let apps = [
            app("pin", &[], true),
            app("both", &[1, 2], false),
            app("second", &[3], false),
            app("pin-second", &[4], true),
            app("unknown", &[5], false),
        ];
        let monitors = HashMap::from([(1, 10), (2, 20), (3, 20), (4, 20)]);
        let ids = |list: &[DesktopApp]| -> Vec<String> {
            list.iter().map(|a| a.app_id.clone()).collect()
        };
        let first = on_monitor(&apps, &monitors, 10);
        assert_eq!(ids(&first), ["pin", "both", "pin-second", "unknown"]);
        assert_eq!(
            (&first[1].windows, &first[1].elsewhere),
            (&vec![1], &vec![2])
        );
        // Open on the other monitor only: a click goes to that window.
        assert!(first[2].windows.is_empty());
        assert_eq!(
            first[2].action(0),
            crate::actions::Action::ActivateApp {
                desktop: 0,
                windows: vec![4]
            }
        );
        let second = on_monitor(&apps, &monitors, 20);
        assert_eq!(
            ids(&second),
            ["pin", "both", "second", "pin-second", "unknown"]
        );
    }

    #[test]
    fn the_next_monitor_goes_around() {
        let mut state = SystemState {
            monitors: vec![(10, 1)],
            ..Default::default()
        };
        assert_eq!(state.next_monitor(10), None);
        state.monitors.push((20, 2));
        assert_eq!(state.next_monitor(10), Some((20, 2)));
        assert_eq!(state.next_monitor(20), Some((10, 1)));
        assert_eq!(state.next_monitor(99), None);
    }

    #[test]
    fn keyboards_step_around_and_match_other_countries() {
        let layout = |handle| norbanner_shell::keyboard::Layout {
            handle,
            name: String::new(),
            language: String::new(),
            code: String::new(),
        };
        let view = KeyboardView {
            layouts: vec![layout(0x080A_240A), layout(0x0409_0409)],
            current: 0x0409_0409,
        };
        assert_eq!(view.step(1), Some(0x080A_240A));
        assert_eq!(view.step(-1), Some(0x080A_240A));
        assert_eq!(view.installed(0x080A_080A), 0x080A_240A);
        assert_eq!(view.installed(0x040A_0C0A), 0x080A_240A);
        assert_eq!(view.installed(0x0409_0409), 0x0409_0409);
        assert_eq!(view.installed(0x0407_0407), 0x0407_0407);
    }
}
