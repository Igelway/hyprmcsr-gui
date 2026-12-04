//! hyprmcsr-viewer: low-latency mode viewer. Captures the centred region of the
//! monitor the game window lives on via wlr-screencopy (shm, damage-driven) and
//! shows it with nearest-neighbour zoom (e.g. Boat Eye 32x2) on another monitor.
//! It does not touch the obs-vkcapture socket, so OBS can record alongside it.
use std::ffi::CString;
use std::num::NonZeroU32;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use glutin::config::ConfigTemplateBuilder;
use glutin::context::{
    ContextApi, ContextAttributesBuilder, NotCurrentGlContext, PossiblyCurrentContext, Version,
};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use glutin_winit::DisplayBuilder;
use memmap2::MmapMut;
use raw_window_handle::HasWindowHandle;
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Fullscreen, Window, WindowId};

/// A captured frame, shared with the GL thread. The map stays valid until the
/// capture thread reuses the buffer, which happens only after this frame was
/// acknowledged.
struct Frame {
    map: Arc<MmapMut>,
    w: i32,
    h: i32,
}

// ---------- capture thread ----------

struct Buffer {
    wl: wl_buffer::WlBuffer,
    pool: wl_shm_pool::WlShmPool,
    map: Arc<MmapMut>,
    w: i32,
    h: i32,
    format: wl_shm::Format,
}

#[derive(Clone, Copy)]
struct PendingBuffer {
    format: wl_shm::Format,
    width: i32,
    height: i32,
    stride: i32,
}

#[derive(Clone)]
struct OutputState {
    proxy: wl_output::WlOutput,
    name: Option<String>,
    size: Option<(i32, i32)>,
    scale: i32,
}

struct CaptureState {
    shm: Option<wl_shm::WlShm>,
    manager: Option<ZwlrScreencopyManagerV1>,
    outputs: Vec<OutputState>,
    pending: Option<PendingBuffer>,
    buffer_done: bool,
    ready: bool,
    failed: bool,
}

impl CaptureState {
    fn new() -> Self {
        Self {
            shm: None,
            manager: None,
            outputs: Vec::new(),
            pending: None,
            buffer_done: false,
            ready: false,
            failed: false,
        }
    }

    fn output_by_name(&self, name: &str) -> Option<&OutputState> {
        self.outputs
            .iter()
            .find(|o| o.name.as_deref() == Some(name))
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for CaptureState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match &interface[..] {
            "wl_shm" => state.shm = Some(registry.bind(name, 1, qh, ())),
            "wl_output" if version >= 4 => {
                let out = registry.bind::<wl_output::WlOutput, _, _>(name, 4, qh, ());
                state.outputs.push(OutputState {
                    proxy: out,
                    name: None,
                    size: None,
                    scale: 1,
                });
            }
            "zwlr_screencopy_manager_v1" => {
                state.manager = Some(registry.bind(name, version.min(3), qh, ()));
            }
            _ => {}
        }
    }
}

delegate_noop!(CaptureState: ignore wl_shm::WlShm);
delegate_noop!(CaptureState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(CaptureState: ignore wl_buffer::WlBuffer);
delegate_noop!(CaptureState: ignore ZwlrScreencopyManagerV1);

impl Dispatch<wl_output::WlOutput, ()> for CaptureState {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let entry = match state.outputs.iter_mut().find(|o| o.proxy == *output) {
            Some(e) => e,
            None => return,
        };
        match event {
            wl_output::Event::Name { name } => entry.name = Some(name),
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => entry.size = Some((width, height)),
            wl_output::Event::Scale { factor } => entry.scale = factor,
            _ => {}
        }
    }
}

impl Dispatch<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, ()> for CaptureState {
    fn event(
        state: &mut Self,
        _proxy: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                let format = match format {
                    WEnum::Value(f) => f,
                    WEnum::Unknown(raw) => {
                        eprintln!("unsupported shm format {raw:#x}");
                        state.failed = true;
                        return;
                    }
                };
                state.pending = Some(PendingBuffer {
                    format,
                    width: width as i32,
                    height: height as i32,
                    stride: stride as i32,
                });
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => state.buffer_done = true,
            zwlr_screencopy_frame_v1::Event::Ready { .. } => state.ready = true,
            zwlr_screencopy_frame_v1::Event::Failed => state.failed = true,
            zwlr_screencopy_frame_v1::Event::Damage { .. } => {}
            _ => {}
        }
    }
}

fn memfd(name: &str) -> std::io::Result<std::fs::File> {
    let c = CString::new(name).unwrap();
    let fd = unsafe { libc::memfd_create(c.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

fn make_buffer(
    shm: &wl_shm::WlShm,
    p: PendingBuffer,
    qh: &QueueHandle<CaptureState>,
) -> std::io::Result<Buffer> {
    // Hyprland sends tightly packed rows (minStride); anything else would need
    // UNPACK_ROW handling that GLES2 does not provide.
    assert_eq!(p.stride, p.width * 4, "unexpected capture stride");
    let size = (p.stride * p.height) as usize;
    let file = memfd("hyprmcsr-viewer")?;
    file.set_len(size as u64)?;
    let map = Arc::new(unsafe { MmapMut::map_mut(&file)? });
    let pool = shm.create_pool(file.as_fd(), size as i32, qh, ());
    let wl = pool.create_buffer(0, p.width, p.height, p.stride, p.format, qh, ());
    Ok(Buffer {
        wl,
        pool,
        map,
        w: p.width,
        h: p.height,
        format: p.format,
    })
}

/// Capture loop: wait for the crop size from the GL thread, then repeatedly
/// capture the centred region of the output. The first capture of every region
/// uses plain `copy` (always yields a frame); steady state uses
/// `copy_with_damage`, so frames arrive only when the content changes.
fn capture(
    proxy: EventLoopProxy<Frame>,
    output_name: String,
    crop_rx: Receiver<(u32, u32)>,
    ack_rx: Receiver<()>,
) {
    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("cannot connect to Wayland: {err}");
            std::process::exit(1);
        }
    };
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let mut state = CaptureState::new();
    conn.display().get_registry(&qh, ());
    // Roundtrip 1: globals are discovered and bound by the registry handler.
    // Roundtrip 2: wl_output names and current modes are delivered.
    if queue.roundtrip(&mut state).is_err() || queue.roundtrip(&mut state).is_err() {
        eprintln!("Wayland roundtrip failed while enumerating outputs");
        std::process::exit(1);
    }
    let shm = match state.shm.clone() {
        Some(s) => s,
        None => {
            eprintln!("wl_shm not available");
            std::process::exit(1);
        }
    };
    let manager = match state.manager.clone() {
        Some(m) => m,
        None => {
            eprintln!("zwlr_screencopy_manager_v1 not available (compositor support missing?)");
            std::process::exit(1);
        }
    };
    let Some(output) = state.output_by_name(&output_name).cloned() else {
        let names: Vec<_> = state
            .outputs
            .iter()
            .filter_map(|o| o.name.clone())
            .collect();
        eprintln!("capture output {output_name:?} not found; available: {names:?}");
        std::process::exit(1);
    };
    if output.scale != 1 {
        eprintln!(
            "warning: capture output {} has scale {}; the capture region assumes scale 1",
            output_name, output.scale
        );
    }
    eprintln!("capturing {output_name:?} (damage-driven, cursor excluded)");

    let mut buffer: Option<Buffer> = None;
    let mut crop: Option<(u32, u32)> = None;
    let mut first_of_region = true;
    loop {
        while let Ok(c) = crop_rx.try_recv() {
            if Some(c) != crop {
                crop = Some(c);
                first_of_region = true;
            }
        }
        let crop = match crop {
            Some(c) => c,
            None => match crop_rx.recv() {
                Ok(c) => {
                    crop = Some(c);
                    first_of_region = true;
                    continue;
                }
                Err(_) => return,
            },
        };

        let Some((ow, oh)) = output.size else {
            eprintln!("capture output {output_name:?} has no current mode");
            std::process::exit(1);
        };
        let cw = crop.0.min(ow.max(1) as u32);
        let ch = crop.1.min(oh.max(1) as u32);
        let rx = (ow - cw as i32) / 2;
        let ry = (oh - ch as i32) / 2;

        state.pending = None;
        state.buffer_done = false;
        state.ready = false;
        state.failed = false;
        let frame = manager.capture_output_region(
            0, // overlay_cursor: exclude the pointer
            &output.proxy,
            rx,
            ry,
            cw as i32,
            ch as i32,
            &qh,
            (),
        );
        while !(state.pending.is_some() && state.buffer_done) && !state.failed {
            if queue.blocking_dispatch(&mut state).is_err() {
                eprintln!("Wayland dispatch failed");
                return;
            }
        }
        if state.failed {
            eprintln!("capture frame failed while negotiating buffer");
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let pending = state.pending.take().unwrap();
        if !matches!(
            pending.format,
            wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888
        ) {
            eprintln!("unsupported capture format {:?}", pending.format);
            std::process::exit(1);
        }
        let fresh = buffer.as_ref().is_none_or(|b| {
            (b.w, b.h, b.format) != (pending.width, pending.height, pending.format)
        });
        if fresh {
            if let Some(old) = buffer.take() {
                old.wl.destroy();
                old.pool.destroy();
            }
            buffer = match make_buffer(&shm, pending, &qh) {
                Ok(b) => Some(b),
                Err(err) => {
                    eprintln!("cannot create capture buffer: {err}");
                    std::process::exit(1);
                }
            };
            first_of_region = true;
        }
        let buffer = buffer.as_ref().unwrap();

        if first_of_region || manager.version() < 3 {
            frame.copy(&buffer.wl);
        } else {
            frame.copy_with_damage(&buffer.wl);
        }
        while !state.ready && !state.failed {
            if queue.blocking_dispatch(&mut state).is_err() {
                eprintln!("Wayland dispatch failed");
                return;
            }
        }
        frame.destroy();
        if state.failed {
            eprintln!("capture frame failed (copy); retrying");
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        first_of_region = false;

        let f = Frame {
            map: buffer.map.clone(),
            w: buffer.w,
            h: buffer.h,
        };
        if proxy.send_event(f).is_err() {
            return;
        }
        // Release the buffer only after the GL thread is done reading it.
        if ack_rx.recv().is_err() {
            return;
        }
    }
}

// ---------- GL ----------

struct Gfx {
    ctx: PossiblyCurrentContext,
    surf: Surface<WindowSurface>,
    prog: u32,
    tex: u32,
    tex_size: (i32, i32),
    ov_prog: u32,
    ov_tex: u32,
}

const VS: &str =
    "attribute vec2 p; varying vec2 uv; void main(){ uv=p*0.5+0.5; gl_Position=vec4(p,0.,1.); }";
// The capture is already the crop, so the fragment shader only flips the texture
// (row 0 is the top of the screen) and swaps R/B (XRGB8888 bytes are B,G,R,x).
const FS: &str = "precision highp float; varying vec2 uv; uniform sampler2D t; void main(){ vec2 v = vec2(uv.x, 1.0-uv.y); gl_FragColor = vec4(texture2D(t, v).bgr, 1.0); }";

const OFS: &str = "precision mediump float; varying vec2 uv; uniform sampler2D o; void main(){ gl_FragColor = texture2D(o, vec2(uv.x, 1.0-uv.y)); }";

fn upload_texture(width: u32, height: u32, format: u32, pixels: &[u8]) -> u32 {
    let mut t = 0;
    unsafe {
        gl::GenTextures(1, &mut t);
        gl::BindTexture(gl::TEXTURE_2D, t);
        gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
        gl::TexImage2D(
            gl::TEXTURE_2D,
            0,
            format as i32,
            width as i32,
            height as i32,
            0,
            format,
            gl::UNSIGNED_BYTE,
            pixels.as_ptr() as *const _,
        );
        for (k, v) in [
            (gl::TEXTURE_MIN_FILTER, gl::NEAREST),
            (gl::TEXTURE_MAG_FILTER, gl::NEAREST),
            (gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE),
            (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE),
        ] {
            gl::TexParameteri(gl::TEXTURE_2D, k, v as i32);
        }
    }
    t
}

fn load_overlay(path: &str) -> u32 {
    let Ok(file) = std::fs::File::open(path) else {
        eprintln!("cannot open overlay {path:?}");
        return 0;
    };
    let dec = png::Decoder::new(std::io::BufReader::new(file));
    let Ok(mut r) = dec.read_info() else {
        eprintln!("cannot read overlay {path:?}");
        return 0;
    };
    let Some(size) = r.output_buffer_size() else {
        return 0;
    };
    let mut buf = vec![0; size];
    let Ok(info) = r.next_frame(&mut buf) else {
        return 0;
    };
    let fmt = match info.color_type {
        png::ColorType::Rgba => gl::RGBA,
        png::ColorType::Rgb => gl::RGB,
        _ => {
            eprintln!("overlay {path:?} must be RGB or RGBA");
            return 0;
        }
    };
    upload_texture(info.width, info.height, fmt, &buf)
}

/// Default overlay: the measuring ruler (18 alternating blocks labelled
/// 9..1 | 1..9 in the middle of the view), drawn in code so that no image file
/// is required. `overlay: "<path>"` replaces it, `overlay: "none"` turns the
/// overlay off.
fn generated_overlay() -> u32 {
    const W: u32 = 1920;
    const H: u32 = 1080;
    const SEGMENTS: u32 = 18;
    const BAND_H: u32 = 90;
    const SCALE: u32 = 5;
    const GLYPH_W: u32 = 5 * SCALE;
    const GLYPH_H: u32 = 7 * SCALE;
    const ORANGE: [u8; 3] = [255, 115, 40];
    const RED: [u8; 3] = [255, 0, 59];
    // 5x7 bitmap digits 1..9, one bit per pixel, MSB on the left.
    const DIGITS: [[u8; 7]; 9] = [
        [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
    ];

    let mut pixels = vec![0u8; (W * H * 4) as usize];
    let band_w = W * 3 / 10;
    let x0 = (W - band_w) / 2;
    let y0 = (H - BAND_H) / 2;
    let seg_w = band_w / SEGMENTS;

    for y in y0..y0 + BAND_H {
        for x in x0..x0 + band_w {
            let segment = (x - x0) / seg_w;
            let color = if segment % 2 == 0 { ORANGE } else { RED };
            let at = ((y * W + x) * 4) as usize;
            pixels[at..at + 3].copy_from_slice(&color);
            pixels[at + 3] = 255;
        }
    }

    // Vertical centre line: 5 px wide, its right edge on the image centre
    // (columns 955..959 at 1920 width), over the full height like the ruler
    // image. Drawn last so it stays continuous across the band and digits.
    let line_right = W / 2;
    for x in line_right - 5..line_right {
        for y in 0..H {
            let at = ((y * W + x) * 4) as usize;
            pixels[at..at + 3].fill(255);
            pixels[at + 3] = 255;
        }
    }

    for segment in 0..SEGMENTS {
        let digit = if segment < 9 {
            9 - segment
        } else {
            segment - 8
        };
        let glyph = DIGITS[(digit - 1) as usize];
        let gx = x0 + segment * seg_w + (seg_w - GLYPH_W) / 2;
        let gy = y0 + (BAND_H - GLYPH_H) / 2;
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..5u32 {
                if bits & (1u8 << (4 - col)) == 0 {
                    continue;
                }
                for dy in 0..SCALE {
                    for dx in 0..SCALE {
                        let x = gx + col * SCALE + dx;
                        let y = gy + row as u32 * SCALE + dy;
                        let at = ((y * W + x) * 4) as usize;
                        pixels[at..at + 3].fill(255);
                        pixels[at + 3] = 255;
                    }
                }
            }
        }
    }

    upload_texture(W, H, gl::RGBA, &pixels)
}

fn link(fs: &str) -> u32 {
    unsafe {
        let p = gl::CreateProgram();
        gl::AttachShader(p, compile(gl::VERTEX_SHADER, VS));
        gl::AttachShader(p, compile(gl::FRAGMENT_SHADER, fs));
        let n = CString::new("p").unwrap();
        gl::BindAttribLocation(p, 0, n.as_ptr());
        gl::LinkProgram(p);
        p
    }
}

fn compile(kind: u32, src: &str) -> u32 {
    unsafe {
        let s = gl::CreateShader(kind);
        let c = CString::new(src).unwrap();
        gl::ShaderSource(s, 1, &c.as_ptr(), std::ptr::null());
        gl::CompileShader(s);
        let mut ok = 0;
        gl::GetShaderiv(s, gl::COMPILE_STATUS, &mut ok);
        if ok == 0 {
            panic!("shader fehlerhaft");
        }
        s
    }
}

impl Gfx {
    fn upload(&mut self, f: &Frame) {
        unsafe {
            if self.tex == 0 {
                gl::GenTextures(1, &mut self.tex);
                gl::BindTexture(gl::TEXTURE_2D, self.tex);
                for (k, v) in [
                    (gl::TEXTURE_MIN_FILTER, gl::NEAREST),
                    (gl::TEXTURE_MAG_FILTER, gl::NEAREST),
                    (gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE),
                    (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE),
                ] {
                    gl::TexParameteri(gl::TEXTURE_2D, k, v as i32);
                }
            }
            gl::BindTexture(gl::TEXTURE_2D, self.tex);
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
            if self.tex_size != (f.w, f.h) {
                gl::TexImage2D(
                    gl::TEXTURE_2D,
                    0,
                    gl::RGBA as i32,
                    f.w,
                    f.h,
                    0,
                    gl::RGBA,
                    gl::UNSIGNED_BYTE,
                    f.map.as_ptr() as *const _,
                );
            } else {
                gl::TexSubImage2D(
                    gl::TEXTURE_2D,
                    0,
                    0,
                    0,
                    f.w,
                    f.h,
                    gl::RGBA,
                    gl::UNSIGNED_BYTE,
                    f.map.as_ptr() as *const _,
                );
            }
        }
        self.tex_size = (f.w, f.h);
    }

    fn draw(&self, win: (u32, u32)) {
        unsafe {
            gl::Viewport(0, 0, win.0 as i32, win.1 as i32);
            gl::ClearColor(0., 0., 0., 1.);
            gl::Clear(gl::COLOR_BUFFER_BIT);
            if self.tex != 0 {
                gl::UseProgram(self.prog);
                gl::DrawArrays(gl::TRIANGLE_STRIP, 0, 4);
            }
        }
        if self.ov_tex != 0 {
            unsafe {
                gl::UseProgram(self.ov_prog);
                gl::ActiveTexture(gl::TEXTURE0);
                gl::BindTexture(gl::TEXTURE_2D, self.ov_tex);
                gl::Enable(gl::BLEND);
                gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
                gl::DrawArrays(gl::TRIANGLE_STRIP, 0, 4);
                gl::Disable(gl::BLEND);
                gl::BindTexture(gl::TEXTURE_2D, self.tex);
            }
        }
        self.surf.swap_buffers(&self.ctx).unwrap();
    }

    /// The viewer window stays mapped for the whole session; while no viewer
    /// mode is active it shows black instead of disappearing.
    fn draw_black(&self, win: (u32, u32)) {
        unsafe {
            gl::Viewport(0, 0, win.0 as i32, win.1 as i32);
            gl::ClearColor(0., 0., 0., 1.);
            gl::Clear(gl::COLOR_BUFFER_BIT);
        }
        self.surf.swap_buffers(&self.ctx).unwrap();
    }
}

struct App {
    window: Option<Window>,
    gfx: Option<Gfx>,
    monitor: Option<String>,
    overlay: Option<String>,
    visible_file: Option<PathBuf>,
    visible: bool,
    zoom: (f64, f64),
    /// Fixed captured region `(width, height)`; wins over `zoom` when set.
    crop: Option<(u32, u32)>,
    min_frame: Option<Duration>,
    crop_tx: Sender<(u32, u32)>,
    ack_tx: Sender<()>,
    last: Instant,
    frames: u32,
    t_frame: Instant,
    needs_draw: bool,
}

impl App {
    /// The captured region: a fixed crop when configured, otherwise the window
    /// divided by the zoom. A fixed crop keeps the field of view when the
    /// viewer window is resized.
    fn send_crop(&self, w: u32, h: u32) {
        let (cw, ch) = match self.crop {
            Some((cw, ch)) => (cw.max(1), ch.max(1)),
            None => (
                ((w as f64 / self.zoom.0).floor().max(1.0)) as u32,
                ((h as f64 / self.zoom.1).floor().max(1.0)) as u32,
            ),
        };
        let _ = self.crop_tx.send((cw, ch));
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
}

impl ApplicationHandler<Frame> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title("hyprmcsr-viewer")
            .with_name("hyprmcsr-viewer", "hyprmcsr-viewer")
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
        let prog = unsafe {
            let p = link(FS);
            let quad: [f32; 8] = [-1., -1., 1., -1., -1., 1., 1., 1.];
            let mut vbo = 0;
            gl::GenBuffers(1, &mut vbo);
            gl::BindBuffer(gl::ARRAY_BUFFER, vbo);
            gl::BufferData(
                gl::ARRAY_BUFFER,
                32,
                quad.as_ptr() as *const _,
                gl::STATIC_DRAW,
            );
            gl::EnableVertexAttribArray(0);
            gl::VertexAttribPointer(0, 2, gl::FLOAT, 0, 0, std::ptr::null());
            p
        };
        let ov_prog = link(OFS);
        let ov_tex = match self.overlay.as_deref().map(str::trim) {
            None | Some("") => generated_overlay(),
            Some("none") => 0,
            Some(path) => load_overlay(path),
        };
        self.gfx = Some(Gfx {
            ctx,
            surf,
            prog,
            ov_prog,
            ov_tex,
            tex: 0,
            tex_size: (0, 0),
        });
        self.send_crop(sz.width, sz.height);
        window.request_redraw();
        self.window = Some(window);
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, f: Frame) {
        let capped = self.min_frame.is_some_and(|d| self.t_frame.elapsed() < d);
        if !capped {
            if let Some(g) = self.gfx.as_mut() {
                g.upload(&f);
                self.needs_draw = self.visible;
            }
        }
        drop(f);
        // Release the capture buffer now that the GL thread is done reading it.
        let _ = self.ack_tx.send(());
        if self.needs_draw {
            self.t_frame = Instant::now();
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.poll_visibility();
        if self.visible_file.is_some() {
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
                if let Some(g) = &self.gfx {
                    g.surf.resize(
                        &g.ctx,
                        NonZeroU32::new(s.width.max(1)).unwrap(),
                        NonZeroU32::new(s.height.max(1)).unwrap(),
                    );
                }
                self.send_crop(s.width, s.height);
            }
            WindowEvent::RedrawRequested => {
                let window = self.window.as_ref().unwrap();
                let s = window.inner_size();
                if !self.visible {
                    if let Some(g) = &self.gfx {
                        g.draw_black((s.width, s.height));
                    }
                    self.needs_draw = false;
                    return;
                }
                if !self.needs_draw {
                    return;
                }
                self.needs_draw = false;
                self.gfx.as_ref().unwrap().draw((s.width, s.height));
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

fn main() {
    // Usage: hyprmcsr-viewer --capture NAME [--monitor NAME|INDEX] [--zoom ZX ZY]
    //                      [--crop CW CH] [--overlay PATH] [--fps N] [--visible-file PATH]
    let args: Vec<String> = std::env::args().collect();
    let (crop_tx, crop_rx) = std::sync::mpsc::channel();
    let (ack_tx, ack_rx) = std::sync::mpsc::channel();
    let mut app = App {
        window: None,
        gfx: None,
        monitor: None,
        overlay: None,
        visible_file: None,
        visible: true,
        zoom: (1.0, 1.0),
        crop: None,
        min_frame: None,
        crop_tx,
        ack_tx,
        last: Instant::now(),
        frames: 0,
        t_frame: Instant::now(),
        needs_draw: false,
    };
    let mut capture_output: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--capture" => {
                capture_output = Some(args[i + 1].clone());
                i += 1
            }
            "--monitor" => {
                app.monitor = Some(args[i + 1].clone());
                i += 1
            }
            "--zoom" => {
                app.zoom = (args[i + 1].parse().unwrap(), args[i + 2].parse().unwrap());
                i += 2
            }
            "--crop" => {
                app.crop = Some((args[i + 1].parse().unwrap(), args[i + 2].parse().unwrap()));
                i += 2
            }
            "--overlay" => {
                app.overlay = Some(args[i + 1].clone());
                i += 1
            }
            "--fps" => {
                let fps: u32 = args[i + 1].parse().unwrap();
                app.min_frame = Some(Duration::from_micros(1_000_000 / fps.max(1) as u64));
                i += 1
            }
            "--visible-file" => {
                app.visible_file = Some(PathBuf::from(&args[i + 1]));
                i += 1
            }
            _ => {}
        }
        i += 1;
    }
    let Some(capture_output) = capture_output else {
        eprintln!(
            "usage: hyprmcsr-viewer --capture OUTPUT [--monitor OUTPUT] [--zoom X Y] [--crop W H] [--overlay PATH] [--fps N] [--visible-file PATH]"
        );
        std::process::exit(1);
    };
    app.visible = app.read_visibility();
    let el = EventLoop::<Frame>::with_user_event().build().unwrap();
    el.set_control_flow(ControlFlow::Wait);
    let proxy = el.create_proxy();
    std::thread::spawn(move || capture(proxy, capture_output, crop_rx, ack_rx));
    el.run_app(&mut app).unwrap();
}
