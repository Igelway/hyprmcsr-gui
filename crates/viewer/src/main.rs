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
    /// Per region: a frame was uploaded and its buffer is still held; the ack
    /// goes out at `next[region]`.
    pending: Vec<bool>,
    /// Per region: the next capture slot, on a fixed raster.
    next: Vec<Instant>,
    /// Per region: an upload is waiting for the next draw. Only feeds the
    /// `superseded` counter; cleared on every draw.
    uploaded: Vec<bool>,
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
    draws: u32,
    captures: u32,
    uploads: u32,
    superseded: u32,
    /// Global draw slot. Uploads are never dropped, only the redraw is paced.
    next_draw: Instant,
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
        let now = Instant::now();
        let region_count = regions.len();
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
                pending: vec![false; region_count],
                // The first capture may start immediately.
                next: vec![now; region_count],
                uploaded: vec![false; region_count],
            });
        }
        self.next_draw = now;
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

    /// Requests a redraw if the global draw slot is due and schedules the next
    /// one. The draw clock is independent of how many frames were uploaded.
    fn request_draw_if_due(&mut self, now: Instant, min: Duration) {
        if now < self.next_draw {
            return;
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        self.next_draw = next_slot(self.next_draw, min, now);
    }

    /// Marks every region's uploaded texture as drawn, for the `superseded`
    /// counter.
    fn clear_uploaded(&mut self) {
        if let Some(running) = self
            .projector
            .as_mut()
            .and_then(|projector| projector.running.as_mut())
        {
            running.uploaded.fill(false);
        }
    }
}

/// The next slot on a fixed raster. A frame arrives slightly after its slot;
/// as long as it is early enough, the next slot stays `slot + min`, so the
/// per-region rate is exactly the cap and small delays do not accumulate. A
/// late or idle region starts a fresh slot from `now` instead of bursting to
/// catch up.
fn next_slot(slot: Instant, min: Duration, now: Instant) -> Instant {
    if slot + min <= now {
        now + min
    } else {
        slot + min
    }
}

/// What one captured frame does in the current state.
#[derive(Debug, PartialEq, Eq)]
enum FrameAction {
    /// A frame of a replaced capture set: no upload, no ack.
    Stale,
    /// Not drawn (hidden): release the capture thread immediately.
    Release,
    /// Uncapped and visible: upload and redraw immediately, exactly as before.
    Direct,
    /// Capped and visible: upload, but hold the ack until the region's slot.
    Paced,
}

fn frame_action(current: bool, visible: bool, capped: bool) -> FrameAction {
    if !current {
        return FrameAction::Stale;
    }
    if !visible {
        return FrameAction::Release;
    }
    if capped {
        FrameAction::Paced
    } else {
        FrameAction::Direct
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
        let now = Instant::now();
        let action = frame_action(
            frame.generation == self.generation,
            self.visible,
            self.min_frame.is_some(),
        );
        if action == FrameAction::Stale {
            // A frame of a replaced capture set: its thread already saw the
            // senders drop, so it needs neither an upload nor an ack.
            return;
        }
        self.captures += 1;
        let region = frame.region;
        match action {
            FrameAction::Release => {
                let ack = self.ack(region);
                drop(frame);
                if let Some(ack) = ack {
                    let _ = ack.send(());
                }
            }
            FrameAction::Direct => {
                // Uncapped: upload and draw immediately, as before.
                if let Some(gfx) = self.gfx.as_mut() {
                    gfx.upload(&frame);
                }
                self.uploads += 1;
                self.needs_draw = true;
                let ack = self.ack(region);
                drop(frame);
                if let Some(ack) = ack {
                    let _ = ack.send(());
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            FrameAction::Paced => {
                let min = self.min_frame.expect("a paced frame implies an fps cap");
                // Always upload a visible frame; only the ack and the draw are
                // paced, so the capture thread waits in `recv()` instead of
                // producing frames that would be discarded.
                if let Some(gfx) = self.gfx.as_mut() {
                    gfx.upload(&frame);
                }
                self.uploads += 1;
                self.needs_draw = true;
                if let Some(running) = self
                    .projector
                    .as_mut()
                    .and_then(|projector| projector.running.as_mut())
                {
                    running.next[region] = next_slot(running.next[region], min, now);
                    running.pending[region] = true;
                    if running.uploaded[region] {
                        self.superseded += 1;
                    } else {
                        running.uploaded[region] = true;
                    }
                }
                drop(frame);
                self.request_draw_if_due(now, min);
            }
            FrameAction::Stale => unreachable!(),
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.poll_control();
        let now = Instant::now();
        // Release every held ack whose region slot is due: this is what paces
        // the capture threads.
        if let Some(running) = self
            .projector
            .as_mut()
            .and_then(|projector| projector.running.as_mut())
        {
            for (region, pending) in running.pending.iter_mut().enumerate() {
                if *pending && now >= running.next[region] {
                    let _ = running.acks[region].send(());
                    *pending = false;
                }
            }
        }
        let Some(min) = self.min_frame else {
            // Cheap wake-up to pick up the control file; uncapped frames
            // themselves are damage-driven and draw immediately.
            el.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(16)));
            return;
        };
        if self.needs_draw && now >= self.next_draw {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            self.next_draw = next_slot(self.next_draw, min, now);
        }
        // Wake at the earliest due region ack or draw slot, but at least every
        // 16 ms to poll the control file.
        let mut wake = now + Duration::from_millis(16);
        if let Some(running) = self
            .projector
            .as_ref()
            .and_then(|projector| projector.running.as_ref())
        {
            for (region, pending) in running.pending.iter().enumerate() {
                if *pending && running.next[region] < wake {
                    wake = running.next[region];
                }
            }
        }
        if self.needs_draw && self.next_draw < wake {
            wake = self.next_draw;
        }
        el.set_control_flow(ControlFlow::WaitUntil(wake));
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
                    self.clear_uploaded();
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
                self.clear_uploaded();
                self.draws += 1;
                if self.last.elapsed().as_secs() >= 2 {
                    eprintln!(
                        "{:.0} fps ({} captures, {} uploads, {} superseded)",
                        self.draws as f32 / self.last.elapsed().as_secs_f32(),
                        self.captures,
                        self.uploads,
                        self.superseded
                    );
                    self.draws = 0;
                    self.captures = 0;
                    self.uploads = 0;
                    self.superseded = 0;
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
                min_frame = Some(Duration::from_secs_f64(1.0 / fps.max(1) as f64));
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
        draws: 0,
        captures: 0,
        uploads: 0,
        superseded: 0,
        next_draw: Instant::now(),
        needs_draw: false,
    };
    el.run_app(&mut app).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_slot_stays_on_the_grid_when_a_frame_arrives_early() {
        let base = Instant::now();
        let min = Duration::from_millis(33);
        let now = base + Duration::from_millis(3);
        assert_eq!(next_slot(base, min, now), base + min);
    }

    #[test]
    fn next_slot_does_not_burst_after_a_late_or_idle_region() {
        let base = Instant::now();
        let min = Duration::from_millis(33);
        // Exactly at the slot: start a fresh slot from now, not one from the
        // old raster that would fire immediately.
        assert_eq!(next_slot(base, min, base + min), base + min + min);
        // A long idle region starts from now instead of replaying stale slots.
        let now = base + Duration::from_secs(1);
        assert_eq!(next_slot(base, min, now), now + min);
    }

    #[test]
    fn next_slot_does_not_drift_over_sixty_slots() {
        let base = Instant::now();
        let min = Duration::from_micros(16_667); // 60 fps
        let mut slot = base;
        for step in 1..=60u32 {
            // Each frame arrives a little after its slot, well within `min`.
            let now = slot + Duration::from_micros(2_000);
            slot = next_slot(slot, min, now);
            assert_eq!(slot, base + min * step);
        }
    }

    #[test]
    fn an_uncapped_visible_frame_is_uploaded_and_acked_immediately() {
        assert_eq!(frame_action(true, true, false), FrameAction::Direct);
    }

    #[test]
    fn a_hidden_frame_is_released_without_upload_or_pacing() {
        assert_eq!(frame_action(true, false, false), FrameAction::Release);
        assert_eq!(frame_action(true, false, true), FrameAction::Release);
    }

    #[test]
    fn a_stale_generation_frame_is_ignored_completely() {
        assert_eq!(frame_action(false, true, false), FrameAction::Stale);
        assert_eq!(frame_action(false, true, true), FrameAction::Stale);
    }

    #[test]
    fn a_capped_visible_frame_is_paced() {
        assert_eq!(frame_action(true, true, true), FrameAction::Paced);
    }
}
