//! What a frame costs, off the screen, with the user's own settings:
//! `cargo test --release -p norbanner frame_cost -- --ignored --nocapture`.

use std::{sync::Arc, time::Duration};

use anyhow::Context;
use norbanner_shell::wallpaper;
use norbanner_theme::{Theme, Variant};
use windows::Win32::System::Threading::GetCurrentThread;

use super::*;
use crate::{
    modules::widgets,
    state::{ActiveWindow, Clock, LyricsView},
};

/// Processor cycles this thread has used, in millions: its time is only
/// counted in steps of 15 ms, and depends on the speed it runs at.
fn mega_cycles() -> f64 {
    let mut cycles = 0;
    // SAFETY: The out-pointer is a valid local.
    let _ = unsafe {
        windows::Win32::System::WindowsProgramming::QueryThreadCycleTime(
            GetCurrentThread(),
            &mut cycles,
        )
    };
    cycles as f64 / 1e6
}

/// Draws `frame` many times: millions of cycles of the processor and
/// milliseconds of the graphics card for each.
fn cost(gpu: &Gpu, name: &str, mut frame: impl FnMut(u32)) {
    for i in 0..10 {
        frame(i);
    }
    const FRAMES: u32 = 150;
    let before = mega_cycles();
    let card: f64 = (0..FRAMES).map(|i| gpu.timed(|| frame(i))).sum();
    let cpu = mega_cycles() - before;
    println!(
        "{name:<28} cpu {:6.2} Mcycles   gpu {:6.2} ms",
        cpu / f64::from(FRAMES),
        card / f64::from(FRAMES)
    );
}

/// What a frame needs: the user's settings and wallpaper, and a song.
struct Stage {
    config: Config,
    palette: Palette,
    launcher: LauncherState,
    state: SystemState,
}

const SIZE: (i32, i32) = (1366, 768);

fn stage() -> Result<Stage> {
    // SAFETY: COM for this test thread.
    let _ = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        )
    };
    register_class()?;
    let (config, _) = norbanner_config::load_or_default(&norbanner_config::default_path());
    let (w, _) = SIZE;
    let wall = wallpaper::current()
        .and_then(|path| wallpaper::full(&path, w as u32))
        .context("no wallpaper")?;
    let source = norbanner_theme::source_from_pixels(&wallpaper::pixels_of(&wall)).unwrap_or(0);
    let mut palette = Theme::from_source(source, true, Variant::Fidelity).palette;
    if config.theme.liquid_glass {
        palette = palette.liquid(true);
    }
    let apps = norbanner_shell::apps::list();
    let mut launcher = LauncherState::default();
    launcher.refresh(&apps, &config);
    let mut song = crate::media::Track::default();
    song.title = "Rain Over Me".into();
    song.artist = "Pitbull".into();
    song.playing = true;
    song.timeline = crate::media::Timeline::starting(Duration::from_secs(60), 1.0);
    let lrc: String = (0..20)
        .map(|i| {
            format!(
                "[00:{:02}.00]Let it rain over me, let it rain tonight\n",
                i * 3
            )
        })
        .collect();
    let mut state = SystemState {
        clock: Clock::now(),
        apps: Arc::new(apps),
        wallpaper: Some((1, Arc::new(wall))),
        active: Some(ActiveWindow {
            hwnd: 0,
            title: "Explorador de archivos".into(),
            app_id: "Microsoft.Windows.Explorer".into(),
        }),
        media: Some(song),
        cover_color: Some(palette.primary),
        lyrics: Some(LyricsView {
            lines: Arc::new(norbanner_core::lyrics::parse(&lrc)),
            current: Some(0),
            previous: None,
            changed: Instant::now(),
            words: 0,
            previous_words: 0,
            word_changed: Instant::now(),
            offset_ms: 20_000,
            offset_changed: None,
        }),
        ..Default::default()
    };
    state.spectrum.level = 0.5;
    Ok(Stage {
        config,
        palette,
        launcher,
        state,
    })
}

#[test]
#[ignore = "measures; needs a GPU and the user's settings"]
fn frame_cost() -> Result<()> {
    let gpu = Gpu::new()?;
    let Stage {
        config,
        palette,
        launcher,
        mut state,
    } = stage()?;
    let (w, h) = SIZE;
    let rect = RECT {
        left: -20_000,
        top: 0,
        right: -20_000 + w,
        bottom: h,
    };
    let mut screen = Screen::new(&gpu, 1, rect, 1.0)?;
    let tokens = Tokens::for_scale(&config, 1.0);
    let session = SessionState::default();
    for (name, pane, neon) in [
        ("bar, panes + neon", "pane", true),
        ("bar, panes", "pane", false),
        ("bar, clear + neon", "clear", true),
    ] {
        let mut config = config.clone();
        config.theme.glass_frame = pane.into();
        config.appearance.neon_frame = neon;
        cost(&gpu, name, |_| {
            let _ = screen.draw(
                &gpu,
                &config,
                &tokens,
                &palette,
                &state,
                &launcher,
                &session,
                Instant::now(),
            );
        });
    }
    // Looking whether Wallpaper Engine runs, as every few seconds.
    let before = mega_cycles();
    for _ in 0..100 {
        let _ = wallpaper::engine_folder();
    }
    println!(
        "wallpaper engine {:.3} Mcycles",
        (mega_cycles() - before) / 100.0
    );
    let all = config.desktop.widgets.clone();
    let mut sets = vec![("desktop, no widgets".to_string(), Vec::new())];
    sets.extend(
        all.iter()
            .map(|w| (format!("desktop, {} {}", w.kind, w.style), vec![w.clone()])),
    );
    sets.push(("desktop, all".into(), all.clone()));
    for (name, set) in sets {
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        cost(&gpu, &name, |_| {
            let mut glass = crate::ui::glass(&config, &palette);
            if let Some((look, _)) = &mut glass {
                look.wallpaper = gpu.wallpaper_picture(&state.wallpaper, w as u32, h as u32);
            }
            let mut hits = Vec::new();
            let _ = gpu.frame_clear(&mut screen.surface, 96.0, |p| {
                p.glass = glass;
                let mut ui = Ui {
                    p,
                    pal: &palette,
                    t: &tokens,
                    config: &config,
                    state: &state,
                    hits: &mut hits,
                    pointer: None,
                    pressed: false,
                    now: Instant::now(),
                    layer: palette.surface_container,
                };
                widgets::draw(
                    &mut ui,
                    bounds,
                    &set,
                    widgets::DeskView::default(),
                    widgets::DeskExtras {
                        icons: &[],
                        fences: &[],
                        band: None,
                        dragged: None,
                        hover: None,
                        hover_left: None,
                        slots: &[],
                        targets: &[],
                        drop_fence: None,
                        drop_fade: 0.0,
                        palettes: (palette, palette, true),
                    },
                );
            });
        });
    }
    // Only the widgets that move, as while a song plays.
    let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
    let safe = widgets::safe_area(&config, &tokens, bounds);
    let placed: Vec<(usize, Rect)> = all
        .iter()
        .enumerate()
        .map(|(i, w)| (i, widgets::rect_of(w, bounds, safe)))
        .collect();
    let moving = widgets::moving(&all, &placed, &[], bounds);
    println!("{} of {} widgets move", moving.len(), all.len());
    let parts: Vec<RECT> = moving
        .iter()
        .map(|(_, _, reach)| widgets::pixels(*reach, 1.0))
        .collect();
    if parts.is_empty() {
        return Ok(());
    }
    cost(&gpu, "desktop, what moves", |_| {
        let mut hits = Vec::new();
        let _ = gpu.frame_parts(&mut screen.surface, 96.0, &parts, |p| {
            p.glass = crate::ui::glass(&config, &palette);
            let mut ui = Ui {
                p,
                pal: &palette,
                t: &tokens,
                config: &config,
                state: &state,
                hits: &mut hits,
                pointer: None,
                pressed: false,
                now: Instant::now(),
                layer: palette.surface_container,
            };
            widgets::draw_moving(
                &mut ui,
                bounds,
                &all,
                &moving,
                (palette, palette, true),
                widgets::DeskView::default(),
            );
        });
    });
    // Drawn in parts or whole, the picture is the same: a still moment of a
    // song, with the two buffers holding what each way left in them.
    if let Some(song) = &mut state.media {
        song.timeline = crate::media::Timeline::starting(Duration::from_secs(60), 0.0);
    }
    let still = Instant::now();
    for (pane, neon) in [("pane", true), ("soft", true), ("clear", false)] {
        let mut config = config.clone();
        config.theme.glass_frame = pane.into();
        config.appearance.neon_frame = neon;
        let mut pictures = Vec::new();
        for fresh in [true, false] {
            screen.dirty = true;
            for _ in 0..7 {
                screen.draw(
                    &gpu, &config, &tokens, &palette, &state, &launcher, &session, still,
                )?;
                screen.dirty = fresh;
            }
            pictures.push(screen.surface.pixels(&gpu)?);
        }
        println!("bar {pane}: differs by {:?}", apart(&pictures));
    }
    let mut pictures = Vec::new();
    for whole in [true, false] {
        for n in 0..6 {
            let mut hits = Vec::new();
            let draw = |p: &mut crate::render::Painter| {
                let mut ui = Ui {
                    p,
                    pal: &palette,
                    t: &tokens,
                    config: &config,
                    state: &state,
                    hits: &mut hits,
                    pointer: None,
                    pressed: false,
                    now: still,
                    layer: palette.surface_container,
                };
                let palettes = (palette, palette, true);
                if whole || n < 2 {
                    let extras = widgets::DeskExtras {
                        icons: &[],
                        fences: &[],
                        band: None,
                        dragged: None,
                        hover: None,
                        hover_left: None,
                        slots: &[],
                        targets: &[],
                        drop_fence: None,
                        drop_fade: 0.0,
                        palettes,
                    };
                    widgets::draw(&mut ui, bounds, &all, widgets::DeskView::default(), extras);
                } else {
                    widgets::draw_moving(
                        &mut ui,
                        bounds,
                        &all,
                        &moving,
                        palettes,
                        widgets::DeskView::default(),
                    );
                }
            };
            if whole || n < 2 {
                gpu.frame_clear(&mut screen.surface, 96.0, draw)?;
            } else {
                gpu.frame_parts(&mut screen.surface, 96.0, &parts, draw)?;
            }
        }
        pictures.push(screen.surface.pixels(&gpu)?);
    }
    if let Some(folder) = std::env::var_os("NORBANNER_PREVIEW") {
        std::fs::write(
            std::path::Path::new(&folder).join("desk.bgra"),
            &pictures[1].bgra,
        )?;
    }
    println!("desktop: differs by {:?}", apart(&pictures));
    Ok(())
}

/// Private memory in RAM, what Task Manager shows, and all of it, in MB.
fn memory() -> (f64, f64) {
    use windows::Win32::System::{
        ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
        },
        Threading::GetCurrentProcess,
    };
    let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
    let size = size_of_val(&m) as u32;
    // SAFETY: The structure and its size match.
    let _ = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut m).cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        )
    };
    let mb = |v: usize| v as f64 / 1024.0 / 1024.0;
    (mb(m.PrivateWorkingSetSize), mb(m.PrivateUsage))
}

/// What the shell holds in memory as it starts and stays still:
/// `cargo test --release -p norbanner memory_held -- --ignored --nocapture`.
#[test]
#[ignore = "measures; needs a GPU and the user's settings"]
fn memory_held() -> Result<()> {
    let say = |what: &str| {
        let (ram, all) = memory();
        println!("{what:<28} {ram:6.1} MB in RAM {all:6.1} MB private");
    };
    say("nothing");
    let gpu = Gpu::new()?;
    say("graphics");
    let Stage {
        config,
        palette,
        launcher,
        mut state,
    } = stage()?;
    say("wallpaper and apps");
    let (w, h) = SIZE;
    let rect = RECT {
        left: -20_000,
        top: 0,
        right: -20_000 + w,
        bottom: h,
    };
    let mut screen = Screen::new(&gpu, 1, rect, 1.0)?;
    let mut desk = Screen::new(&gpu, 1, rect, 1.0)?;
    let tokens = Tokens::for_scale(&config, 1.0);
    let session = SessionState::default();
    let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
    let mut draw = |state: &SystemState, frames: u32| -> Result<()> {
        for _ in 0..frames {
            screen.dirty = true;
            screen.draw(
                &gpu,
                &config,
                &tokens,
                &palette,
                state,
                &launcher,
                &session,
                Instant::now(),
            )?;
            let mut hits = Vec::new();
            gpu.frame_clear(&mut desk.surface, 96.0, |p| {
                p.glass = crate::ui::glass(&config, &palette);
                let mut ui = Ui {
                    p,
                    pal: &palette,
                    t: &tokens,
                    config: &config,
                    state,
                    hits: &mut hits,
                    pointer: None,
                    pressed: false,
                    now: Instant::now(),
                    layer: palette.surface_container,
                };
                if let Some((number, wall)) = &state.wallpaper {
                    let key = crate::state::image_key(&format!("perf-wall:{number}"));
                    ui.p.image(key, wall, bounds, 0.0);
                }
                widgets::draw(
                    &mut ui,
                    bounds,
                    &config.desktop.widgets,
                    widgets::DeskView::default(),
                    widgets::DeskExtras {
                        icons: &[],
                        fences: &[],
                        band: None,
                        dragged: None,
                        hover: None,
                        hover_left: None,
                        slots: &[],
                        targets: &[],
                        drop_fence: None,
                        drop_fade: 0.0,
                        palettes: (palette, palette, true),
                    },
                );
            })?;
        }
        Ok(())
    };
    draw(&state, 1)?;
    say("a frame");
    draw(&state, 300)?;
    say("300 frames");
    if let Some((number, wall)) = state.wallpaper.clone() {
        let cut = norbanner_shell::subject::Subject::find(&wall);
        println!("subject: {}", cut.is_some());
        state.subject = Some((number, cut.map(Arc::new)));
    }
    say("subject looked for");
    draw(&state, 300)?;
    say("300 frames with it");
    // The welcome, from its first frame to its last.
    use crate::modules::overlay::Overlay;
    let mut welcome = Overlay::star_play();
    for step in 0..400_u64 {
        if let Overlay::StarPlay { start, .. } = &mut welcome {
            let back = Duration::from_millis(step * 30);
            *start = Instant::now().checked_sub(back).unwrap_or(*start);
        }
        state.overlay = Some(welcome);
        draw(&state, 1)?;
    }
    state.overlay = None;
    draw(&state, 10)?;
    say("the welcome, gone");
    gpu.rest();
    norbanner_shell::power::release_heap();
    say("after a rest");
    draw(&state, 20)?;
    say("20 frames more");
    if std::env::var_os("NORBANNER_HOLD").is_some() {
        println!("process {}", std::process::id());
        std::thread::sleep(Duration::from_secs(45));
        say("a while later");
    }
    Ok(())
}

/// The largest difference between two pictures, and how many bytes differ
/// by more than 2.
fn apart(pictures: &[norbanner_shell::icons::IconImage]) -> (u8, usize) {
    let pairs = || pictures[0].bgra.iter().zip(&pictures[1].bgra);
    (
        pairs().map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0),
        pairs().filter(|(a, b)| a.abs_diff(**b) > 2).count(),
    )
}
