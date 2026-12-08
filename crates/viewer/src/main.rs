//! hyprmcsr-viewer: the projector window. It captures regions of an output via
//! wlr-screencopy (shm, damage-driven) and draws them as panes at fixed
//! destinations, 1:1 or magnified with nearest-neighbour scaling. Everything it
//! shows is described by a control file the core rewrites on every mode switch
//! (`projector.json`); the window itself is mapped once per session. It does not
//! touch the obs-vkcapture socket, so OBS can record alongside it.

mod capture;
mod control;
mod eyezoom;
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

/// The last valid control file and the captures it asked for.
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
    /// Window class (`app_id`).
    class: String,
    monitor: Option<String>,
    control_file: PathBuf,
    visible: bool,
    min_frame: Option<Duration>,
    /// Bumped whenever the capture set is replaced, so frames of the previous
    /// set are dropped instead of being drawn into the new textures.
    generation: u64,
    projector: Option<Projector>,
    control_error: Option<String>,
    last: Instant,
    frames: u32,
    t_frame: Instant,
    needs_draw: bool,
}

impl App {
    /// Reads the control file and keeps the last valid state when it is invalid.
    /// It is a few hundred bytes, so reading it every wake-up is cheaper than
    /// tracking mtimes.
    fn poll_control(&mut self) {
        let Ok(text) = std::fs::read_to_string(&self.control_file) else {
            return;
        };
        if self.projector.as_ref().is_some_and(|p| p.text == text) {
            return;
        }
        match Control::parse(&text) {
            Ok(control) => {
                let plan = control.plan();
                let visible = control.visible && !control.panes.is_empty();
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
                // Every control-file change redraws once. A pane or background
                // can change while the projector stays visible, and then no
                // capture-set change would otherwise request a frame.
                self.needs_draw = visible;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            Err(err) => {
                // One line per distinct error, no log spam; the last valid
                // state stays on screen.
                if self.control_error.as_deref() != Some(err.as_str()) {
                    eprintln!(
                        "invalid control file {}: {err}",
                        self.control_file.display()
                    );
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
            let _ = target.send(Target {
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
        self.projector
            .as_ref()
            .and_then(|projector| projector.running.as_ref())
            .and_then(|running| running.acks.get(region))
            .cloned()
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
                    overlay: gfx.pane_overlay(pane),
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
        self.gfx = Some(Gfx::new(ctx, surf));
        self.window = Some(window);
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
        self.poll_control();
        // Cheap wake-up to pick up the control file; frames themselves are
        // damage-driven.
        el.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(16),
        ));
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
            }
            WindowEvent::RedrawRequested => {
                let s = self.window.as_ref().unwrap().inner_size();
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
                let background_path = self
                    .projector
                    .as_ref()
                    .and_then(|projector| projector.control.background.clone());
                let background = self
                    .gfx
                    .as_mut()
                    .and_then(|gfx| gfx.background(background_path.as_deref()));
                let panes = self.draw_panes();
                if let Some(gfx) = self.gfx.as_ref() {
                    gfx.draw(win, &panes, background);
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
    monitor: Option<String>,
    min_frame: Option<Duration>,
    control_file: PathBuf,
    class: String,
}

fn parse_args() -> Options {
    // Usage: hyprmcsr-viewer --monitor NAME|INDEX --control PATH [--fps N]
    //                      [--class APP_ID]
    let args: Vec<String> = std::env::args().collect();
    let mut monitor = None;
    let mut min_frame = None;
    let mut control_file = None;
    let mut class = "hyprmcsr-viewer".to_string();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--monitor" => {
                monitor = Some(args[i + 1].clone());
                i += 1
            }
            "--fps" => {
                let fps: u32 = args[i + 1].parse().unwrap();
                min_frame = Some(Duration::from_micros(1_000_000 / fps.max(1) as u64));
                i += 1
            }
            "--control" => {
                control_file = Some(PathBuf::from(&args[i + 1]));
                i += 1
            }
            "--class" => {
                class = args[i + 1].clone();
                i += 1
            }
            _ => {}
        }
        i += 1;
    }
    let Some(control_file) = control_file else {
        eprintln!(
            "usage: hyprmcsr-viewer --monitor OUTPUT --control PATH [--fps N] [--class APP_ID]"
        );
        std::process::exit(1);
    };
    Options {
        monitor,
        min_frame,
        control_file,
        class,
    }
}

fn main() {
    let options = parse_args();
    let el = EventLoop::<Frame>::with_user_event().build().unwrap();
    el.set_control_flow(ControlFlow::Wait);
    let mut app = App {
        proxy: el.create_proxy(),
        window: None,
        gfx: None,
        class: options.class,
        monitor: options.monitor,
        control_file: options.control_file,
        // The control file decides; until it was read the window is black.
        visible: false,
        min_frame: options.min_frame,
        generation: 0,
        projector: None,
        control_error: None,
        last: Instant::now(),
        frames: 0,
        t_frame: Instant::now(),
        needs_draw: false,
    };
    el.run_app(&mut app).unwrap();
}
