//! hyprmcsr-viewer: obs-vkcapture compatible viewer. Accepts the game's DMA-BUFs over the vkcapture socket,
//! imports them via EGL and shows a centred crop with nearest-neighbour zoom (e.g. Boat Eye 32x2).
use std::ffi::{c_void, CString};
use std::num::NonZeroU32;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::time::Instant;

use glutin::config::ConfigTemplateBuilder;
use glutin::context::{
    ContextApi, ContextAttributesBuilder, NotCurrentGlContext, PossiblyCurrentContext, Version,
};
use glutin::display::{AsRawDisplay, GetGlDisplay, GlDisplay, RawDisplay};
use glutin::surface::{GlSurface, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use glutin_winit::DisplayBuilder;
use nix::sys::socket::{recvmsg, send, ControlMessageOwned, MsgFlags};
use raw_window_handle::HasWindowHandle;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Fullscreen, Window, WindowId};

struct Frame {
    fds: Vec<OwnedFd>,
    w: i32,
    h: i32,
    fourcc: u32,
    strides: [i32; 4],
    offsets: [i32; 4],
    modifier: u64,
    flip: bool,
}

// ---------- vkcapture-Server ----------
fn server(proxy: EventLoopProxy<Frame>, uuid: [u8; 16]) {
    let addr = SocketAddr::from_abstract_name(b"/com/obsproject/vkcapture").unwrap();
    let listener = match UnixListener::bind_addr(&addr) {
        Ok(l) => l,
        Err(err) => {
            eprintln!(
                "cannot bind @/com/obsproject/vkcapture ({err}); is OBS or another viewer running?"
            );
            std::process::exit(1);
        }
    };
    eprintln!("lausche auf @/com/obsproject/vkcapture");
    for conn in listener.incoming() {
        let Ok(conn) = conn else { continue };
        let fd = conn.as_raw_fd();
        let mut hdr = [0u8; 128];
        let Ok(n) = nix::unistd::read(&conn, &mut hdr) else {
            continue;
        };
        if n < 49 {
            continue;
        }
        let exe = String::from_utf8_lossy(hdr[1..49].split(|b| *b == 0).next().unwrap());
        eprintln!("client: {exe}");
        let mut ctrl = [0u8; 32];
        ctrl[0] = 1; // capturing
        ctrl[4..20].copy_from_slice(&uuid);
        if send(fd, &ctrl, MsgFlags::empty()).is_err() {
            continue;
        }
        loop {
            let mut buf = [0u8; 128];
            let mut iov = [std::io::IoSliceMut::new(&mut buf)];
            let mut cmsg = nix::cmsg_space!([RawFd; 4]);
            let Ok(msg) = recvmsg::<()>(fd, &mut iov, Some(&mut cmsg), MsgFlags::empty()) else {
                break;
            };
            let nbytes = msg.bytes;
            if nbytes == 0 {
                eprintln!("client weg");
                break;
            }
            let mut fds = vec![];
            for c in msg.cmsgs().unwrap() {
                if let ControlMessageOwned::ScmRights(v) = c {
                    fds.extend(v.into_iter().map(|f| unsafe { OwnedFd::from_raw_fd(f) }));
                }
            }
            if buf[0] != 11 || nbytes != 128 {
                continue;
            }
            let i32at = |o: usize| i32::from_le_bytes(buf[o..o + 4].try_into().unwrap());
            let f = Frame {
                fds,
                w: i32at(2),
                h: i32at(6),
                fourcc: i32at(10) as u32,
                strides: [i32at(14), i32at(18), i32at(22), i32at(26)],
                offsets: [i32at(30), i32at(34), i32at(38), i32at(42)],
                modifier: u64::from_le_bytes(buf[46..54].try_into().unwrap()),
                flip: buf[58] != 0,
            };
            eprintln!(
                "texture {}x{} fourcc={:#x} mod={:#x} fds={} flip={}",
                f.w,
                f.h,
                f.fourcc,
                f.modifier,
                f.fds.len(),
                f.flip
            );
            if proxy.send_event(f).is_err() {
                return;
            }
        }
    }
}

// ---------- EGL-Import ----------
type CreateImage = unsafe extern "C" fn(
    *const c_void,
    *const c_void,
    u32,
    *const c_void,
    *const i32,
) -> *const c_void;
type DestroyImage = unsafe extern "C" fn(*const c_void, *const c_void) -> u32;
type TargetTex = unsafe extern "C" fn(u32, *const c_void);

struct Gfx {
    ctx: PossiblyCurrentContext,
    surf: Surface<WindowSurface>,
    egl_dpy: *const c_void,
    create_image: CreateImage,
    destroy_image: DestroyImage,
    target_tex: TargetTex,
    prog: u32,
    tex: u32,
    image: *const c_void,
    tex_size: (i32, i32),
    flip: bool,
    u: [i32; 4],
    ov_prog: u32,
    ov_tex: u32,
}

const VS: &str =
    "attribute vec2 p; varying vec2 uv; void main(){ uv=p*0.5+0.5; gl_Position=vec4(p,0.,1.); }";
const FS: &str = "precision highp float; varying vec2 uv; uniform sampler2D t; uniform vec2 centre; uniform vec2 crop; uniform vec2 tsz; uniform float flip;
void main(){ float vy = mix(1.0-uv.y, uv.y, flip); vec2 px = centre + (vec2(uv.x, vy)-0.5)*crop; gl_FragColor = vec4(texture2D(t, px/tsz).rgb, 1.0); }";

const OFS: &str = "precision mediump float; varying vec2 uv; uniform sampler2D o; void main(){ gl_FragColor = texture2D(o, vec2(uv.x, 1.0-uv.y)); }";

fn load_overlay(path: &str) -> Option<u32> {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    let fmt = match info.color_type {
        png::ColorType::Rgba => gl::RGBA,
        png::ColorType::Rgb => gl::RGB,
        _ => return None,
    };
    let mut t = 0;
    unsafe {
        gl::GenTextures(1, &mut t);
        gl::BindTexture(gl::TEXTURE_2D, t);
        gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
        gl::TexImage2D(
            gl::TEXTURE_2D,
            0,
            fmt as i32,
            info.width as i32,
            info.height as i32,
            0,
            fmt,
            gl::UNSIGNED_BYTE,
            buf.as_ptr() as *const _,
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
    Some(t)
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
    fn import(&mut self, f: &Frame) {
        let mut a: Vec<i32> = vec![0x3057, f.w, 0x3056, f.h, 0x3271, f.fourcc as i32];
        let planes = [
            (0x3272, 0x3273, 0x3274, 0x3443, 0x3444),
            (0x3275, 0x3276, 0x3277, 0x3445, 0x3446),
            (0x3278, 0x3279, 0x327A, 0x3447, 0x3448),
            (0x3440, 0x3441, 0x3442, 0x3449, 0x344A),
        ];
        for (i, p) in planes.iter().enumerate().take(f.fds.len().min(4)) {
            a.extend([
                p.0,
                f.fds[i].as_raw_fd(),
                p.1,
                f.offsets[i],
                p.2,
                f.strides[i],
                p.3,
                f.modifier as u32 as i32,
                p.4,
                (f.modifier >> 32) as u32 as i32,
            ]);
        }
        a.push(0x3038);
        unsafe {
            let img = (self.create_image)(
                self.egl_dpy,
                std::ptr::null(),
                0x3270,
                std::ptr::null(),
                a.as_ptr(),
            );
            if img.is_null() {
                eprintln!("eglCreateImage fehlgeschlagen");
                return;
            }
            if !self.image.is_null() {
                (self.destroy_image)(self.egl_dpy, self.image);
            }
            self.image = img;
            if self.tex == 0 {
                gl::GenTextures(1, &mut self.tex);
            }
            gl::BindTexture(gl::TEXTURE_2D, self.tex);
            (self.target_tex)(gl::TEXTURE_2D, img);
            for (k, v) in [
                (gl::TEXTURE_MIN_FILTER, gl::NEAREST),
                (gl::TEXTURE_MAG_FILTER, gl::NEAREST),
                (gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE),
                (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE),
            ] {
                gl::TexParameteri(gl::TEXTURE_2D, k, v as i32);
            }
        }
        self.tex_size = (f.w, f.h);
        self.flip = f.flip;
        eprintln!("importiert");
    }

    fn draw(&self, win: (u32, u32), zoom: (f32, f32)) {
        unsafe {
            gl::Viewport(0, 0, win.0 as i32, win.1 as i32);
            gl::ClearColor(0., 0., 0., 1.);
            gl::Clear(gl::COLOR_BUFFER_BIT);
            if self.tex != 0 {
                let (tw, th) = (self.tex_size.0 as f32, self.tex_size.1 as f32);
                gl::UseProgram(self.prog);
                gl::Uniform2f(self.u[0], (tw / 2.0).floor(), (th / 2.0).floor());
                gl::Uniform2f(self.u[1], win.0 as f32 / zoom.0, win.1 as f32 / zoom.1);
                gl::Uniform2f(self.u[2], tw, th);
                gl::Uniform1f(self.u[3], if self.flip { 1.0 } else { 0.0 });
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
}

struct App {
    window: Option<Window>,
    gfx: Option<Gfx>,
    monitor: Option<String>,
    overlay: Option<String>,
    min_frame: std::time::Duration,
    zoom: (f32, f32),
    last: Instant,
    frames: u32,
    t_frame: Instant,
}

impl ApplicationHandler<Frame> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title("vkviewer")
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
        let egl_dpy = match dpy.raw_display() {
            RawDisplay::Egl(p) => p,
            _ => panic!("kein EGL"),
        };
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
        let proc = |n: &str| dpy.get_proc_address(&CString::new(n).unwrap());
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
        let ov_tex = self.overlay.as_deref().and_then(load_overlay).unwrap_or(0);
        let loc =
            |n: &str| unsafe { gl::GetUniformLocation(prog, CString::new(n).unwrap().as_ptr()) };
        unsafe {
            self.gfx = Some(Gfx {
                egl_dpy,
                create_image: std::mem::transmute::<*const c_void, CreateImage>(proc(
                    "eglCreateImageKHR",
                )),
                destroy_image: std::mem::transmute::<*const c_void, DestroyImage>(proc(
                    "eglDestroyImageKHR",
                )),
                target_tex: std::mem::transmute::<*const c_void, TargetTex>(proc(
                    "glEGLImageTargetTexture2DOES",
                )),
                u: [loc("centre"), loc("crop"), loc("tsz"), loc("flip")],
                ctx,
                surf,
                prog,
                ov_prog,
                ov_tex,
                tex: 0,
                image: std::ptr::null(),
                tex_size: (0, 0),
                flip: false,
            });
        }
        window.request_redraw();
        self.window = Some(window);
    }

    fn user_event(&mut self, _: &ActiveEventLoop, f: Frame) {
        if let Some(g) = self.gfx.as_mut() {
            g.import(&f);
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
            }
            WindowEvent::RedrawRequested => {
                let w = self.window.as_ref().unwrap();
                let s = w.inner_size();
                self.gfx
                    .as_ref()
                    .unwrap()
                    .draw((s.width, s.height), self.zoom);
                self.frames += 1;
                if self.last.elapsed().as_secs() >= 2 {
                    eprintln!(
                        "{:.0} fps",
                        self.frames as f32 / self.last.elapsed().as_secs_f32()
                    );
                    self.frames = 0;
                    self.last = Instant::now();
                }
                let spent = self.t_frame.elapsed();
                if spent < self.min_frame {
                    std::thread::sleep(self.min_frame - spent);
                }
                self.t_frame = Instant::now();
                w.request_redraw();
            }
            _ => {}
        }
    }
}

fn main() {
    // Usage: hyprmcsr-viewer [--monitor NAME|INDEX] [--zoom ZX ZY] [--uuid hex32]
    let args: Vec<String> = std::env::args().collect();
    let mut app = App {
        window: None,
        gfx: None,
        monitor: None,
        overlay: None,
        min_frame: std::time::Duration::from_micros(1_000_000 / 288),
        zoom: (32.0, 2.0),
        last: Instant::now(),
        frames: 0,
        t_frame: Instant::now(),
    };
    let mut uuid = [0u8; 16];
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--monitor" => {
                app.monitor = Some(args[i + 1].clone());
                i += 1
            }
            "--zoom" => {
                app.zoom = (args[i + 1].parse().unwrap(), args[i + 2].parse().unwrap());
                i += 2
            }
            "--overlay" => {
                app.overlay = Some(args[i + 1].clone());
                i += 1
            }
            "--fps" => {
                app.min_frame = std::time::Duration::from_micros(
                    1_000_000 / args[i + 1].parse::<u64>().unwrap(),
                );
                i += 1
            }
            "--uuid" => {
                for k in 0..16 {
                    uuid[k] = u8::from_str_radix(&args[i + 1][k * 2..k * 2 + 2], 16).unwrap();
                }
                i += 1
            }
            _ => {}
        }
        i += 1;
    }
    let el = EventLoop::<Frame>::with_user_event().build().unwrap();
    el.set_control_flow(ControlFlow::Poll);
    let proxy = el.create_proxy();
    std::thread::spawn(move || server(proxy, uuid));
    el.run_app(&mut app).unwrap();
}
