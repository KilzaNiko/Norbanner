//! Norbanner settings: a separate process that exists only while its window is
//! open. It edits `shell.json` and tells the running shell to reload it.
//!
//! With `--update` it opens no window: the shell starts it that way once a
//! day, while the user is away, to look for a newer version. It installs it
//! (automatic updates) or tells the shell, which shows a bubble. It exits as
//! soon as it is done.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod fonts;
mod plugins;
mod wallpapers;

use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::Duration,
};

use norbanner_config::Config;
use norbanner_shell::{autostart, launcher, shell_link};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindowBuilder};
use tauri_plugin_updater::{Update, UpdaterExt};

/// The shell is installed next to this app.
fn shell_exe() -> io::Result<PathBuf> {
    Ok(env::current_exe()?.with_file_name("norbanner.exe"))
}

#[tauri::command]
fn get_config() -> Result<Config, String> {
    read_config(&norbanner_config::default_path())
}

fn read_config(path: &Path) -> Result<Config, String> {
    let (config, error) = norbanner_config::load_or_default(path);
    match error {
        Some(error) => Err(error.to_string()),
        None => Ok(config),
    }
}

/// The defaults live in `norbanner-config`; the window asks for them to reset.
#[tauri::command]
fn default_config() -> Config {
    Config::default()
}

/// The connected monitors, with their stable ids for `bar.monitors`.
#[tauri::command]
async fn list_monitors() -> Vec<norbanner_shell::monitors::Monitor> {
    tauri::async_runtime::spawn_blocking(norbanner_shell::monitors::list)
        .await
        .unwrap_or_default()
}

/// Merges `patch` (nested objects merge) into `shell.json`.
#[tauri::command]
async fn set_config(patch: serde_json::Value) -> Result<Config, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let config = norbanner_config::patch(&norbanner_config::default_path(), patch)
            .map_err(|error| error.to_string())?;
        shell_link::notify_config_changed();
        Ok(config)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Read-only animation preference for the Settings view. Windows remains
/// the source of truth; the shell owns status-item preference notifications.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WindowsPreferences {
    animations: bool,
}

#[tauri::command]
fn windows_preferences() -> WindowsPreferences {
    WindowsPreferences {
        animations: norbanner_shell::system::animations_enabled(),
    }
}

/// The page of Windows Settings with that switch: "Animation effects" on
/// Windows 11, "Show animations in Windows" on Windows 10.
#[tauri::command]
fn open_animation_settings() -> Result<(), String> {
    let page = if norbanner_shell::system::is_windows_11() {
        "ms-settings:easeofaccess-visualeffects"
    } else {
        "ms-settings:easeofaccess-display"
    };
    launcher::open(page).map_err(|error| error.to_string())
}

/// The Material You colours the shell would use with `theme`, as
/// `#rrggbb` per role, so the window can preview (and wear) them.
#[tauri::command]
async fn scheme_preview(
    theme: norbanner_config::ThemeConfig,
    live: String,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use norbanner_config::{Mode, SchemeSource};
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        // SAFETY: COM for this blocking worker thread only.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let source = match theme.source {
            SchemeSource::Wallpaper => norbanner_shell::wallpaper::visible(&live)
                .iter()
                .find_map(|path| norbanner_shell::wallpaper::pixels(path))
                .and_then(|pixels| norbanner_theme::source_from_pixels(&pixels)),
            SchemeSource::Accent => norbanner_shell::system::accent_color()
                .map(|[r, g, b]| (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)),
            SchemeSource::Custom => norbanner_config::parse_hex(&theme.source_color),
        }
        .unwrap_or(norbanner_theme::DEFAULT_SOURCE);
        let dark = match theme.mode {
            Mode::Dark => true,
            Mode::Light => false,
            Mode::System => !norbanner_shell::system::uses_light_theme(),
        };
        let variant = norbanner_theme::Variant::ALL
            .into_iter()
            .find(|v| v.id() == theme.variant)
            .unwrap_or_default();
        let p = norbanner_theme::Theme::from_source(source, dark, variant).palette;
        let roles = [
            ("source", norbanner_theme::Color::from_u32(source)),
            ("primary", p.primary),
            ("onPrimary", p.on_primary),
            ("primaryContainer", p.primary_container),
            ("onPrimaryContainer", p.on_primary_container),
            ("secondary", p.secondary),
            ("secondaryContainer", p.secondary_container),
            ("onSecondaryContainer", p.on_secondary_container),
            ("tertiary", p.tertiary),
            ("tertiaryContainer", p.tertiary_container),
            ("error", p.error),
            ("surface", p.surface),
            ("surfaceContainerLow", p.surface_container_low),
            ("surfaceContainer", p.surface_container),
            ("surfaceContainerHigh", p.surface_container_high),
            ("surfaceContainerHighest", p.surface_container_highest),
            ("onSurface", p.on_surface),
            ("onSurfaceVariant", p.on_surface_variant),
            ("outline", p.outline),
            ("outlineVariant", p.outline_variant),
        ];
        Ok(roles
            .into_iter()
            .map(|(name, colour)| (name.to_string(), format!("#{}", colour.hex())))
            .collect())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn get_autostart() -> Result<bool, String> {
    let shell = shell_exe().map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        Ok(
            autostart::enabled_for(&shell.to_string_lossy()).unwrap_or_else(|error| {
                norbanner_shell::log::line(&format!(
                    "no se pudo consultar el inicio automático: {error}"
                ));
                // The cached choice still lets Settings open if the scheduler
                // service is unavailable. An explicit change reports its error.
                autostart::is_enabled()
            }),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn set_autostart(enabled: bool) -> Result<(), String> {
    let shell = shell_exe().map_err(|error| error.to_string())?;
    let target = enabled.then(|| shell.to_string_lossy().into_owned());
    tauri::async_runtime::spawn_blocking(move || {
        autostart::set(target.as_deref()).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// The update found by the last check, kept until the user installs it.
#[derive(Default)]
struct PendingUpdate(Mutex<Option<Update>>);

/// Asks GitHub Releases for a newer version; returns it, if any. Only runs
/// while Settings is open: the shell itself never touches the network.
#[tauri::command]
async fn check_update(
    app: tauri::AppHandle,
    pending: State<'_, PendingUpdate>,
) -> Result<Option<UpdateInfo>, String> {
    let update = app
        .updater()
        .map_err(|error| error.to_string())?
        .check()
        .await
        .map_err(|error| error.to_string())?;
    let info = update.as_ref().map(|update| UpdateInfo {
        version: update.version.clone(),
        notes: update.body.clone().filter(|notes| is_release_page(notes)),
    });
    *pending.0.lock().map_err(|error| error.to_string())? = update;
    Ok(info)
}

/// What the window shows about an available update.
#[derive(Serialize)]
struct UpdateInfo {
    version: String,
    /// The release page, when the manifest points at one.
    notes: Option<String>,
}

/// Download progress, sent to the window as `update-progress`.
#[derive(Clone, Serialize)]
struct Progress {
    downloaded: u64,
    total: Option<u64>,
}

const RELEASES: &str = "https://github.com/NobodyNot543/Norbanner/releases/";

/// The update manifest is not signed (only the installer is), so the only
/// link it may open is a release page of this repository.
fn is_release_page(url: &str) -> bool {
    url.starts_with(RELEASES) && !url.contains(char::is_whitespace)
}

#[tauri::command]
fn open_release_notes(url: String) -> Result<(), String> {
    if !is_release_page(&url) {
        return Err("enlace no permitido".into());
    }
    launcher::open(&url).map_err(|error| error.to_string())
}

/// Puts the desktop in edit mode, where widgets are added and arranged.
#[tauri::command]
fn edit_desktop() -> Result<(), String> {
    match shell_link::send("desktop edit on") {
        Some(1) => Ok(()),
        _ => Err("Norbanner is not running".into()),
    }
}

/// A fixed destination: this command cannot launch arbitrary frontend input.
#[tauri::command]
async fn open_repository() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        launcher::open("https://github.com/NobodyNot543/Norbanner")
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

/// A small data URI, never a path or screenshot of the user's desktop.
#[tauri::command]
async fn wallpaper_preview() -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        use base64::Engine;
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        // SAFETY: COM for this blocking worker thread only.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let live = get_config().unwrap_or_default().desktop.live_wallpaper;
        let image = norbanner_shell::wallpaper::visible(&live)
            .iter()
            .find_map(|path| norbanner_shell::wallpaper::preview(path, 384))?;
        let mut rgba = image.bgra;
        for pixel in rgba.as_chunks_mut::<4>().0 {
            // Wallpaper decodes are opaque in normal use. Unpremultiply when
            // a PNG wallpaper does carry alpha, before encoding straight RGBA.
            let alpha = u32::from(pixel[3]);
            pixel.swap(0, 2);
            for value in &mut pixel[..3] {
                *value = (u32::from(*value) * 255)
                    .checked_div(alpha)
                    .unwrap_or(0)
                    .min(255) as u8;
            }
        }
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, image.width, image.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().ok()?.write_image_data(&rgba).ok()?;
        }
        Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    })
    .await
    .ok()
    .flatten()
}

/// The wallpaper behind the window, for its glass: width and height (four
/// bytes each), then its pixels. Empty when it is not a picture that stays
/// still, which would not match what is on the screen.
#[tauri::command]
async fn wallpaper_picture(window: tauri::WebviewWindow) -> tauri::ipc::Response {
    let picture = window.hwnd().ok().map(|hwnd| hwnd.0 as isize);
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        if norbanner_shell::wallpaper::engine_showing().is_some() {
            return None;
        }
        let image = norbanner_shell::imagery::wallpaper_behind(picture?, 1600)?;
        let mut bytes = Vec::with_capacity(image.bgra.len() + 8);
        bytes.extend(image.width.to_le_bytes());
        bytes.extend(image.height.to_le_bytes());
        for [b, g, r, _] in image.bgra.as_chunks::<4>().0 {
            bytes.extend([*r, *g, *b, 255]);
        }
        Some(bytes)
    })
    .await;
    tauri::ipc::Response::new(bytes.ok().flatten().unwrap_or_default())
}

/// Asks for an image with Windows' own open dialog; the chosen file's path,
/// or `None` when cancelled. `filter` names the image types in the dialog.
#[tauri::command]
async fn pick_logo(window: tauri::WebviewWindow, filter: String) -> Option<String> {
    let owner = window.hwnd().ok()?.0 as isize;
    tauri::async_runtime::spawn_blocking(move || pick_image(owner, &filter))
        .await
        .ok()
        .flatten()
}

/// A wallpaper picked from disk: the shell plays the ones that move, Windows
/// shows the others.
#[derive(Serialize)]
struct PickedWallpaper {
    path: String,
    moves: bool,
}

const ANIMATIONS: &str = "*.gif;*.mp4;*.m4v;*.webm;*.mkv;*.mov;*.wmv;*.avi";

#[tauri::command]
async fn pick_wallpaper(window: tauri::WebviewWindow, filter: String) -> Option<PickedWallpaper> {
    let patterns = format!("*.jpg;*.jpeg;*.jfif;*.png;*.bmp;*.webp;{ANIMATIONS}");
    let path = pick(window, Some((filter, patterns))).await?;
    let moves = norbanner_shell::wallpaper::media(Path::new(&path))?.moves();
    Some(PickedWallpaper { path, moves })
}

#[tauri::command]
async fn pick_animation(window: tauri::WebviewWindow, filter: String) -> Option<String> {
    let path = pick(window, Some((filter, ANIMATIONS.into()))).await?;
    norbanner_shell::wallpaper::media(Path::new(&path))
        .is_some_and(norbanner_shell::wallpaper::Media::moves)
        .then_some(path)
}

#[tauri::command]
async fn pick_folder(window: tauri::WebviewWindow) -> Option<String> {
    pick(window, None).await
}

/// Windows' dialog over `window`: for files of `filter` (a name and its
/// patterns), or for a folder without one.
async fn pick(window: tauri::WebviewWindow, filter: Option<(String, String)>) -> Option<String> {
    let owner = window.hwnd().ok()?.0 as isize;
    tauri::async_runtime::spawn_blocking(move || {
        pick_path(
            owner,
            filter
                .as_ref()
                .map(|(name, patterns)| (name.as_str(), patterns.as_str())),
        )
    })
    .await
    .ok()
    .flatten()
}

/// Where the launcher's `>wallpaper` looks, with the folder `configured`.
#[derive(Serialize)]
struct WallpaperFolder {
    /// `chosen`, `missing` (it is gone) or `pictures` (none chosen yet).
    kind: &'static str,
    path: String,
    count: usize,
}

#[tauri::command]
async fn wallpaper_folder(configured: String) -> Result<WallpaperFolder, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use norbanner_shell::wallpaper::{self, Folder};
        let folder = wallpaper::folder(&configured);
        let count = folder.path().map_or(0, |path| wallpaper::list(path).len());
        let (kind, path) = match folder {
            Folder::Chosen(path) => ("chosen", path),
            Folder::Missing(path) => ("missing", path),
            Folder::Pictures(path) => ("pictures", path),
            Folder::None => ("pictures", PathBuf::new()),
        };
        WallpaperFolder {
            kind,
            path: path.to_string_lossy().into_owned(),
            count,
        }
    })
    .await
    .map_err(|error| error.to_string())
}

fn pick_image(owner: isize, filter: &str) -> Option<String> {
    pick_file(owner, filter, "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.ico;*.webp")
}

/// Windows' open dialog for files matching `patterns`, named `filter`.
fn pick_file(owner: isize, filter: &str, patterns: &str) -> Option<String> {
    pick_path(owner, Some((filter, patterns)))
}

/// See [`pick`].
fn pick_path(owner: isize, filter: Option<(&str, &str)>) -> Option<String> {
    use windows::{
        Win32::{
            Foundation::HWND,
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            },
            UI::Shell::{
                Common::COMDLG_FILTERSPEC, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog,
                IFileOpenDialog, SIGDN_FILESYSPATH,
            },
        },
        core::{HSTRING, PCWSTR},
    };
    let filter = filter.map(|(name, patterns)| (HSTRING::from(name), HSTRING::from(patterns)));
    // SAFETY: COM on this worker thread only, balanced by CoUninitialize; the
    // strings outlive the dialog, and the returned path is freed once read.
    unsafe {
        let initialized =
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
        let picked = (|| {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            if let Some((name, patterns)) = &filter {
                let types = [COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name.as_ptr()),
                    pszSpec: PCWSTR(patterns.as_ptr()),
                }];
                dialog.SetFileTypes(&types).ok()?;
            } else {
                let options = dialog.GetOptions().ok()?;
                dialog
                    .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
                    .ok()?;
            }
            dialog.Show(Some(HWND(owner as *mut _))).ok()?;
            let path = dialog
                .GetResult()
                .ok()?
                .GetDisplayName(SIGDN_FILESYSPATH)
                .ok()?;
            let text = path.to_string().ok();
            CoTaskMemFree(Some(path.0 as *const _));
            text
        })();
        if initialized {
            CoUninitialize();
        }
        picked
    }
}

/// The image at `path` as a data URI for the logo preview; `None` when it
/// cannot be read or is not a small image.
#[tauri::command]
async fn logo_preview(path: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        use base64::Engine;
        let path = std::path::Path::new(&path);
        let mime = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "bmp" => "image/bmp",
            "gif" => "image/gif",
            "ico" => "image/x-icon",
            _ => return None,
        };
        if std::fs::metadata(path).ok()?.len() > 8 * 1024 * 1024 {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        Some(format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ))
    })
    .await
    .ok()
    .flatten()
}

/// Downloads the signed installer and runs it; the installer stops the shell,
/// replaces both apps and starts the shell again. This process exits.
#[tauri::command]
async fn install_update(
    app: tauri::AppHandle,
    pending: State<'_, PendingUpdate>,
) -> Result<(), String> {
    // Cloned, not taken: if the download fails the user can try again.
    let update = pending
        .0
        .lock()
        .map_err(|error| error.to_string())?
        .clone()
        .ok_or("no hay ninguna actualización pendiente")?;
    let mut downloaded = 0u64;
    update
        .download_and_install(
            |chunk, total| {
                downloaded += chunk as u64;
                let _ = app.emit("update-progress", Progress { downloaded, total });
            },
            || {},
        )
        .await
        .map_err(|error| error.to_string())
}

/// The argument the shell starts this app with for a background update.
const UPDATE_ARG: &str = "--update";
/// "Update now" in the shell's bubble.
const INSTALL_ARG: &str = "--install-update";

/// "Update now" from the shell's bubble: downloads and installs the newer
/// version at once, telling the bubble how far it got. The installer stops
/// and restarts the shell, whose bubble then says it was updated.
async fn install_now(app: AppHandle) {
    let tell = |what: &str| {
        let _ = shell_link::send(&format!("update {what}"));
    };
    let found = match app
        .updater_builder()
        .timeout(Duration::from_secs(60))
        .restart_after_install(false)
        .build()
    {
        Ok(updater) => updater.check().await.ok().flatten(),
        Err(_) => None,
    };
    match found {
        Some(update) => {
            let mut got: u64 = 0;
            let mut shown = -1_i64;
            let result = update
                .download_and_install(
                    |chunk, total| {
                        got += chunk as u64;
                        if let Some(total) = total.filter(|&total| total > 0) {
                            let percent = (got * 100 / total) as i64;
                            if percent != shown {
                                shown = percent;
                                tell(&format!("progress {:.2}", got as f64 / total as f64));
                            }
                        }
                    },
                    || tell("installing"),
                )
                .await;
            if let Err(error) = result {
                eprintln!("norbanner-settings: actualización: {error}");
                tell("failed");
            }
        }
        None => tell("failed"),
    }
    app.exit(0);
}

/// Checks for a newer version. With automatic updates on, installs it
/// without asking; the installer stops and restarts the shell. Otherwise
/// tells the shell, whose bubble offers to install it here. Exits when
/// there is nothing to do or anything fails: the next try is tomorrow.
async fn update_in_background(app: AppHandle) {
    let config = match get_config() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("norbanner-settings: could not read the configuration: {error}");
            app.exit(0);
            return;
        }
    };
    let found = match app.updater_builder().timeout(Duration::from_secs(60)) {
        // The installer starts the shell again; this app need not come back.
        builder if config.general.check_updates => {
            match builder.restart_after_install(false).build() {
                Ok(updater) => updater.check().await.ok().flatten(),
                Err(_) => None,
            }
        }
        _ => None,
    };
    // Opening Settings meanwhile lands in this process (single instance):
    // then it stays as the user's Settings, which shows the update itself,
    // and installing must not close it under them.
    let window_opened = || app.get_webview_window("main").is_some();
    match found.filter(|_| !window_opened()) {
        Some(update) if config.general.auto_update => {
            if let Err(error) = update.download_and_install(|_, _| {}, || {}).await {
                eprintln!("norbanner-settings: actualización: {error}");
            }
        }
        Some(update) => {
            let _ = shell_link::send(&format!("update available {}", update.version));
        }
        None => {}
    }
    if !window_opened() {
        app.exit(0);
    }
}

/// Opens the Settings window, or brings it forward if it is open.
fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let Some(config) = app.config().app.windows.first() else {
        return;
    };
    if let Err(error) =
        WebviewWindowBuilder::from_config(app, config).and_then(|window| window.build())
    {
        eprintln!("norbanner-settings: {error}");
    }
}

fn main() {
    let install = env::args().any(|arg| arg == INSTALL_ARG);
    let background = install || env::args().any(|arg| arg == UPDATE_ARG);
    // The Start menu entry opens this app: it also brings back a shell the user quit.
    if !background
        && !shell_link::is_running()
        && let Err(error) = shell_exe().and_then(|shell| Command::new(shell).spawn())
    {
        eprintln!("norbanner-settings: could not start the shell: {error}");
    }
    let result = tauri::Builder::default()
        // First, so a second launch exits before doing anything else.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| {
            // The open window checks for updates itself; a background update
            // started meanwhile has nothing to do.
            if !args
                .iter()
                .any(|arg| arg == UPDATE_ARG || arg == INSTALL_ARG)
            {
                show_window(app);
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(PendingUpdate::default())
        .setup(move |app| {
            if install {
                tauri::async_runtime::spawn(install_now(app.handle().clone()));
            } else if background {
                tauri::async_runtime::spawn(update_in_background(app.handle().clone()));
            } else {
                show_window(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            default_config,
            list_monitors,
            set_config,
            get_autostart,
            set_autostart,
            windows_preferences,
            open_animation_settings,
            scheme_preview,
            check_update,
            install_update,
            open_release_notes,
            open_repository,
            edit_desktop,
            wallpaper_preview,
            wallpaper_picture,
            pick_logo,
            pick_wallpaper,
            pick_animation,
            pick_folder,
            wallpaper_folder,
            logo_preview,
            wallpapers::wallpaper_selection,
            wallpapers::apply_wallpaper,
            wallpapers::apply_wallpaper_file,
            wallpapers::wallpaper_engine_running,
            wallpapers::clear_wallpaper,
            fonts::list_fonts,
            fonts::search_google_fonts,
            fonts::install_google_font,
            plugins::list_plugins,
            plugins::refresh_plugins,
            plugins::add_plugin_repository,
            plugins::add_plugin_program,
            plugins::install_plugin,
            plugins::remove_plugin,
            plugins::open_plugin,
            plugins::open_plugin_page
        ])
        .run(tauri::generate_context!());
    if let Err(error) = result {
        eprintln!("norbanner-settings: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn malformed_config_is_reported() {
        let path = env::temp_dir().join(format!(
            "norbanner-settings-config-{}.json",
            std::process::id()
        ));
        assert!(fs::write(&path, "{").is_ok());
        assert!(read_config(&path).is_err());
        let _ = fs::remove_file(path);
    }
}
