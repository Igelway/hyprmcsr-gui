//! hyprmcsr-viewer: low-latency mode viewer. Captures the centred region of the
//! monitor the game window lives on via wlr-screencopy (shm, damage-driven) and
//! shows it with nearest-neighbour zoom (e.g. Boat Eye 32x2) on another monitor.
//! With `--control` it is a projector instead: one fullscreen window that draws
//! several panes of a capture output, as described by a JSON file the core
//! rewrites on every mode switch. It does not touch the obs-vkcapture socket, so
//! OBS can record alongside it.
mod capture;
mod control;
mod gfx;

use std::ffi::CString;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use glutin::config::ConfigTemplateBuilder;
use glutin::context::{ContextApi, ContextAttributesBuilder, NotCurrentGlContext, Version};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use glutin_winit::DisplayBuilder;
use raw_window_handle::HasWindowHandle;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Fullscreen, Window, WindowId};

use capture::{Frame, Target};
use control::{Control, Plan, Rect, Region};
use gfx::{DrawPane, Gfx};

/// A running capture set: one thread and one texture per region.
struct Running {
    capture: String,
    capture_size: Option<[u32; 2]>,
    regions: Vec<Region>,
    /// Kept alive so the capture threads keep waiting for targets; dropping the
    /// senders ends them.
    #[allow(dead_code)]
    targets: Vec<Sender<Target>>,
    acks: Vec<Sender<()>>,
}

/// The projector's last valid control file and the captures it asked for.
struct Projector {
    text: String,
    control: Control,
    plan: Plan,
    running: Option<Running>,
}

struct App {
    proxy: EventLoopProxy<Frame>,
    window: Option<Window>,
    gfx: Option<Gfx>,
    /// Window class (`app_id`); a second viewer (the projector) needs its own.
    class: String,
    monitor: Option<String>,
    capture_output: Option<String>,
    overlay: Option<String>,
    visible_file: Option<PathBuf>,
    control_file: Option<PathBuf>,
    visible: bool,
    zoom: (f64, f64),
    /// Fixed captured region `(width, height)`; wins over `zoom` when set.
    crop: Option<(u32, u32)>,
    min_frame: Option<Duration>,
    /// Bumped whenever the capture set is replaced, so frames of the previous
    /// set are dropped instead of being drawn into the new textures.
    generation: u64,
    /// Legacy viewer: the one capture thread's channels, the resolved overlay.
    legacy: Option<(Sender<Target>, Sender<()>)>,
    legacy_overlay: u32,
    projector: Option<Projector>,
    control_error: Option<String>,
    last: Instant,
    frames: u32,
    t_frame: Instant,
    needs_draw: bool,
}

impl App {
    fn projector_mode(&self) -> bool {
        self.control_file.is_some()
    }

    /// The legacy viewer's captured region: a fixed crop when configured,
    /// otherwise the window divided by the zoom.
    fn crop_size(&self, w: u32, h: u32) -> (u32, u32) {
        match self.crop {
            Some((cw, ch)) => (cw.max(1), ch.max(1)),
            None => (
                ((w as f64 / self.zoom.0).floor().max(1.0)) as u32,
                ((h as f64 / self.zoom.1).floor().max(1.0)) as u32,
            ),
        }
    }

    fn send_crop(&self, w: u32, h: u32) {
        if !self.projector_mode() {
            if let Some((target, _)) = &self.legacy {
                let (cw, ch) = self.crop_size(w, h);
                let _ = target.send(Target::Centred(cw, ch));
            }
        }
    }

    /// Visibility is driven by a one-byte state file the mode switch rewrites.
    /// While hidden the window keeps its size and shows black, so showing it
    /// again never maps a window (no focus steal, no animation).
    fn read_visibility(&self) -> bool {
        match &self.visible_file {
            Some(path) => std::fs::read_to_string(path)
                .map(|text| text.trim() != "0")
                .unwrap_or(false),
            None => true,
        }
    }

    fn poll_visibility(&mut self) {
        if self.visible_file.is_none() {
            return;
        }
        let visible = self.read_visibility();
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        self.needs_draw = visible;
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn spawn_legacy(&mut self, w: u32, h: u32) {
        if self.legacy.is_some() || self.projector_mode() {
            return;
        }
        let Some(output) = self.capture_output.clone() else {
            return;
        };
        let (target, target_rx) = channel();
        let (ack, ack_rx) = channel();
        let (cw, ch) = self.crop_size(w, h);
        let _ = target.send(Target::Centred(cw, ch));
        self.generation += 1;
        let generation = self.generation;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || capture::run(proxy, output, generation, 0, target_rx, ack_rx));
        self.legacy = Some((target, ack));
    }

    /// Reads the control file and keeps the last valid state when it is invalid.
    /// It is a few hundred bytes, so reading it every wake-up (like the visible
    /// file before) is cheaper than tracking mtimes.
    fn poll_control(&mut self) {
        let Some(path) = self.control_file.clone() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        if self.projector.as_ref().is_some_and(|p| p.text == text) {
            return;
        }
        match Control::parse(&text) {
            Ok(control) => {
                let plan = control.plan();
                let visible = control.visible && !control.panes.is_empty();
                let changed = self.visible != visible;
                self.visible = visible;
                self.control_error = None;
                match &mut self.projector {
                    Some(projector) => {
                        projector.text = text;
                        projector.control = control;
                        projector.plan = plan;
                    }
                    None => {
                        self.projector = Some(Projector {
                            text,
                            control,
                            plan,
                            running: None,
                        });
                    }
                }
                self.ensure_captures();
                if changed {
                    self.needs_draw = visible;
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            Err(err) => {
                // One line per distinct error, no log spam; the last valid
                // state stays on screen.
                if self.control_error.as_deref() != Some(err.as_str()) {
                    eprintln!("invalid control file {}: {err}", path.display());
                    self.control_error = Some(err);
                }
            }
        }
    }

    /// Starts, restarts or stops the capture threads so that they match the
    /// current control file. Nothing is captured while the projector is hidden.
    fn ensure_captures(&mut self) {
        let Some(projector) = self.projector.as_ref() else {
            return;
        };
        let desired = if projector.control.wants_capture() {
            Some((
                projector.control.capture.clone().unwrap_or_default(),
                projector.control.capture_size,
                projector.plan.regions.clone(),
            ))
        } else {
            None
        };
        let same = match (&projector.running, &desired) {
            (None, None) => true,
            (Some(running), Some((capture, size, regions))) => {
                &running.capture == capture
                    && &running.capture_size == size
                    && &running.regions == regions
            }
            _ => false,
        };
        if same {
            return;
        }
        // Dropping the senders ends the running threads.
        if let Some(projector) = self.projector.as_mut() {
            projector.running = None;
        }
        let Some((capture, capture_size, regions)) = desired else {
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        let mut targets = Vec::new();
        let mut acks = Vec::new();
        for (index, region) in regions.iter().enumerate() {
            let (target, target_rx) = channel();
            let (ack, ack_rx) = channel();
            let _ = target.send(Target::Rect {
                rect: region.rect,
                cursor: region.cursor,
            });
            let proxy = self.proxy.clone();
            let output = capture.clone();
            std::thread::spawn(move || {
                capture::run(proxy, output, generation, index, target_rx, ack_rx)
            });
            targets.push(target);
            acks.push(ack);
        }
        if let Some(projector) = self.projector.as_mut() {
            projector.running = Some(Running {
                capture,
                capture_size,
                regions,
                targets,
                acks,
            });
        }
    }

    fn ack(&self, region: usize) -> Option<Sender<()>> {
        if let Some(running) = self.projector.as_ref().and_then(|p| p.running.as_ref()) {
            return running.acks.get(region).cloned();
        }
        self.legacy.as_ref().map(|(_, ack)| ack.clone())
    }

    /// The panes to draw for the current state.
    fn draw_panes(&mut self) -> Vec<DrawPane> {
        let projector = self
            .projector
            .as_ref()
            .map(|p| (p.control.panes.clone(), p.plan.clone()));
        let Some((panes, plan)) = projector else {
            return Vec::new();
        };
        let Some(gfx) = self.gfx.as_mut() else {
            return Vec::new();
        };
        panes
            .iter()
            .enumerate()
            .map(|(index, pane)| {
                let region = plan.pane_regions[index];
                DrawPane {
                    tex: region,
                    uv: Rect::texture_rect(&plan.regions[region].rect, &pane.rect()),
                    dst: pane.dst,
                    size: pane.size(),
                    overlay: gfx.pane_overlay(pane.overlay.as_deref()),
                }
            })
            .collect()
    }
}

impl ApplicationHandler<Frame> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title(self.class.clone())
            .with_name(self.class.clone(), self.class.clone())
            .with_inner_size(winit::dpi::PhysicalSize::new(960, 540));
        if let Some(sel) = &self.monitor {
            let m = match sel.parse::<usize>() {
                Ok(i) => el.available_monitors().nth(i),
                Err(_) => el
                    .available_monitors()
                    .find(|m| m.name().as_deref() == Some(sel.as_str())),
            };
            if m.is_none() {
                eprintln!(
                    "monitor {sel:?} not found; available: {:?}",
                    el.available_monitors()
                        .map(|m| m.name())
                        .collect::<Vec<_>>()
                );
            }
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(m)));
        }
        let (window, config) = DisplayBuilder::new()
            .with_window_attributes(Some(attrs))
            .build(el, ConfigTemplateBuilder::new(), |mut c| c.next().unwrap())
            .unwrap();
        let window = window.unwrap();
        let raw = window.window_handle().unwrap().as_raw();
        let dpy = config.display();
        let ctx = unsafe {
            dpy.create_context(
                &config,
                &ContextAttributesBuilder::new()
                    .with_context_api(ContextApi::Gles(Some(Version::new(2, 0))))
                    .build(Some(raw)),
            )
            .unwrap()
        };
        let sz = window.inner_size();
        let surf = unsafe {
            dpy.create_window_surface(
                &config,
                &SurfaceAttributesBuilder::<WindowSurface>::new().build(
                    raw,
                    NonZeroU32::new(sz.width.max(1)).unwrap(),
                    NonZeroU32::new(sz.height.max(1)).unwrap(),
                ),
            )
            .unwrap()
        };
        let ctx = ctx.make_current(&surf).unwrap();
        let _ = surf.set_swap_interval(&ctx, SwapInterval::DontWait);
        gl::load_with(|s| dpy.get_proc_address(&CString::new(s).unwrap()) as *const _);
        let mut gfx = Gfx::new(ctx, surf);
        if !self.projector_mode() {
            self.legacy_overlay = gfx.legacy_overlay(self.overlay.as_deref());
        }
        self.gfx = Some(gfx);
        self.window = Some(window);
        self.spawn_legacy(sz.width, sz.height);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, frame: Frame) {
        let current = frame.generation == self.generation;
        let capped = self.min_frame.is_some_and(|d| self.t_frame.elapsed() < d);
        if current && !capped {
            if let Some(gfx) = self.gfx.as_mut() {
                gfx.upload(&frame);
            }
            self.needs_draw = self.visible;
        }
        // Release the frame's buffer (or let a stale thread notice that its
        // acknowledgement channel is gone) before any redraw.
        let ack = if current {
            self.ack(frame.region)
        } else {
            None
        };
        drop(frame);
        if let Some(ack) = ack {
            let _ = ack.send(());
        }
        if self.needs_draw {
            self.t_frame = Instant::now();
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.poll_visibility();
        self.poll_control();
        if self.projector_mode() || self.visible_file.is_some() {
            // Cheap wake-up to pick up the state file; frames themselves are
            // damage-driven.
            el.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(16),
            ));
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::KeyboardInput { event, .. }
                if event.logical_key
                    == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) =>
            {
                el.exit()
            }
            WindowEvent::Resized(s) => {
                if let Some(gfx) = &self.gfx {
                    gfx.resize(s.width, s.height);
                }
                self.send_crop(s.width, s.height);
            }
            WindowEvent::RedrawRequested => {
                let window = self.window.as_ref().unwrap();
                let s = window.inner_size();
                let win = (s.width, s.height);
                let Some(gfx) = self.gfx.as_ref() else {
                    return;
                };
                if !self.visible {
                    gfx.draw_black(win);
                    self.needs_draw = false;
                    return;
                }
                if !self.needs_draw {
                    return;
                }
                self.needs_draw = false;
                let panes = if self.projector_mode() {
                    self.draw_panes()
                } else {
                    vec![DrawPane {
                        tex: 0,
                        uv: [0.0, 0.0, 1.0, 1.0],
                        dst: [0, 0],
                        size: [win.0 as i32, win.1 as i32],
                        overlay: self.legacy_overlay,
                    }]
                };
                if let Some(gfx) = self.gfx.as_ref() {
                    gfx.draw(win, &panes);
                }
                self.frames += 1;
                if self.last.elapsed().as_secs() >= 2 {
                    eprintln!(
                        "{:.0} fps",
                        self.frames as f32 / self.last.elapsed().as_secs_f32()
                    );
                    self.frames = 0;
                    self.last = Instant::now();
                }
            }
            _ => {}
        }
    }
}

struct Options {
    capture: Option<String>,
    monitor: Option<String>,
    zoom: (f64, f64),
    crop: Option<(u32, u32)>,
    overlay: Option<String>,
    min_frame: Option<Duration>,
    visible_file: Option<PathBuf>,
    control_file: Option<PathBuf>,
    class: String,
}

fn parse_args() -> Options {
    // Usage: hyprmcsr-viewer --capture NAME [--monitor NAME|INDEX] [--zoom ZX ZY]
    //                      [--crop CW CH] [--overlay PATH] [--fps N]
    //                      [--visible-file PATH] [--class APP_ID]
    //        hyprmcsr-viewer --monitor NAME|INDEX --control PATH
    //                      [--fps N] [--class APP_ID]
    let args: Vec<String> = std::env::args().collect();
    let mut options = Options {
        capture: None,
        monitor: None,
        zoom: (1.0, 1.0),
        crop: None,
        overlay: None,
        min_frame: None,
        visible_file: None,
        control_file: None,
        class: "hyprmcsr-viewer".to_string(),
    };
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--capture" => {
                options.capture = Some(args[i + 1].clone());
                i += 1
            }
            "--monitor" => {
                options.monitor = Some(args[i + 1].clone());
                i += 1
            }
            "--zoom" => {
                options.zoom = (args[i + 1].parse().unwrap(), args[i + 2].parse().unwrap());
                i += 2
            }
            "--crop" => {
                options.crop = Some((args[i + 1].parse().unwrap(), args[i + 2].parse().unwrap()));
                i += 2
            }
            "--overlay" => {
                options.overlay = Some(args[i + 1].clone());
                i += 1
            }
            "--fps" => {
                let fps: u32 = args[i + 1].parse().unwrap();
                options.min_frame = Some(Duration::from_micros(1_000_000 / fps.max(1) as u64));
                i += 1
            }
            "--visible-file" => {
                options.visible_file = Some(PathBuf::from(&args[i + 1]));
                i += 1
            }
            "--control" => {
                options.control_file = Some(PathBuf::from(&args[i + 1]));
                i += 1
            }
            "--class" => {
                options.class = args[i + 1].clone();
                i += 1
            }
            _ => {}
        }
        i += 1;
    }
    options
}

fn main() {
    let mut options = parse_args();
    if options.control_file.is_some() {
        // With a control file the core drives everything; the legacy arguments
        // would only conflict.
        options.capture = None;
        options.zoom = (1.0, 1.0);
        options.crop = None;
        options.overlay = None;
        options.visible_file = None;
    } else if options.capture.is_none() {
        eprintln!(
            "usage: hyprmcsr-viewer --capture OUTPUT [--monitor OUTPUT] [--zoom X Y] [--crop W H] [--overlay PATH] [--fps N] [--visible-file PATH] [--class APP_ID]\n       hyprmcsr-viewer --monitor OUTPUT --control PATH [--fps N] [--class APP_ID]"
        );
        std::process::exit(1);
    }
    let el = EventLoop::<Frame>::with_user_event().build().unwrap();
    el.set_control_flow(ControlFlow::Wait);
    let mut app = App {
        proxy: el.create_proxy(),
        window: None,
        gfx: None,
        class: options.class,
        monitor: options.monitor,
        capture_output: options.capture,
        overlay: options.overlay,
        visible_file: options.visible_file,
        control_file: options.control_file,
        visible: false,
        zoom: options.zoom,
        crop: options.crop,
        min_frame: options.min_frame,
        generation: 0,
        legacy: None,
        legacy_overlay: 0,
        projector: None,
        control_error: None,
        last: Instant::now(),
        frames: 0,
        t_frame: Instant::now(),
        needs_draw: false,
    };
    app.visible = if app.projector_mode() {
        // The control file decides; until it was read the window is black.
        false
    } else {
        app.read_visibility()
    };
    el.run_app(&mut app).unwrap();
}
