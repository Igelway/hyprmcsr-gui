//! GL side of the viewer: one texture per capture region, one draw call per
//! pane (`gl::Viewport` selects the destination rectangle), nearest-neighbour
//! magnification and an optional overlay per pane.

use std::collections::HashMap;
use std::ffi::CString;
use std::num::NonZeroU32;

use glutin::context::PossiblyCurrentContext;
use glutin::surface::{GlSurface, Surface, WindowSurface};

use crate::capture::Frame;
use crate::control::{Pane, viewport};
use crate::eyezoom;

pub struct DrawPane {
    /// Index into the capture regions (`Frame::region`).
    pub tex: usize,
    /// Texture rectangle of the pane inside its region: `[u, v, du, dv]`, `v`
    /// from the top.
    pub uv: [f32; 4],
    /// Destination in physical window pixels, top-left origin.
    pub dst: [i32; 2],
    /// Drawn size in physical pixels.
    pub size: [i32; 2],
    /// Overlay texture id, `0` for none.
    pub overlay: u32,
}

struct Tex {
    id: u32,
    size: (i32, i32),
}

pub struct Gfx {
    ctx: PossiblyCurrentContext,
    surf: Surface<WindowSurface>,
    prog: u32,
    ov_prog: u32,
    u_rect: i32,
    textures: Vec<Option<Tex>>,
    ruler: Option<u32>,
    /// Generated EyeZoom rulers, keyed by target size, source width and
    /// `overlayWidth`; regenerated when any of those changes.
    eyezooms: HashMap<(u32, u32, u32, u32), u32>,
    pngs: HashMap<String, u32>,
}

const VS: &str =
    "attribute vec2 p; varying vec2 uv; void main(){ uv=p*0.5+0.5; gl_Position=vec4(p,0.,1.); }";
// The capture is already the region, so the fragment shader only selects the
// pane inside it (row 0 is the top of the screen), flips the texture and swaps
// R/B (XRGB8888 bytes are B,G,R,x).
//
// `uv` is the texel centre `(x + 0.5) / dst_w` of the destination viewport;
// with GL_NEAREST that samples source column `floor((x + 0.5) * src_w / dst_w)`
// (see `control::source_column`), also for the non-integer EyeZoom size.
const FS: &str = "precision highp float; varying vec2 uv; uniform sampler2D t; uniform vec4 rect; void main(){ vec2 v = vec2(rect.x + uv.x*rect.z, rect.y + (1.0-uv.y)*rect.w); gl_FragColor = vec4(texture2D(t, v).bgr, 1.0); }";

const OFS: &str = "precision mediump float; varying vec2 uv; uniform sampler2D o; void main(){ gl_FragColor = texture2D(o, vec2(uv.x, 1.0-uv.y)); }";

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

impl Gfx {
    /// Builds the programs and the vertex quad. The GL context must be current
    /// and `gl::load_with` called already.
    pub fn new(ctx: PossiblyCurrentContext, surf: Surface<WindowSurface>) -> Gfx {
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
        let u_rect = unsafe {
            let n = CString::new("rect").unwrap();
            gl::GetUniformLocation(prog, n.as_ptr())
        };
        Gfx {
            ctx,
            surf,
            prog,
            ov_prog,
            u_rect,
            textures: Vec::new(),
            ruler: None,
            eyezooms: HashMap::new(),
            pngs: HashMap::new(),
        }
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.surf.resize(
            &self.ctx,
            NonZeroU32::new(width.max(1)).unwrap(),
            NonZeroU32::new(height.max(1)).unwrap(),
        );
    }

    /// Uploads a captured frame into the texture of its region.
    pub fn upload(&mut self, frame: &Frame) {
        if self.textures.len() <= frame.region {
            self.textures.resize_with(frame.region + 1, || None);
        }
        unsafe {
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
            let size = (frame.w, frame.h);
            match &self.textures[frame.region] {
                Some(tex) if tex.size == size => {
                    gl::BindTexture(gl::TEXTURE_2D, tex.id);
                    gl::TexSubImage2D(
                        gl::TEXTURE_2D,
                        0,
                        0,
                        0,
                        frame.w,
                        frame.h,
                        gl::RGBA,
                        gl::UNSIGNED_BYTE,
                        frame.map.as_ptr() as *const _,
                    );
                }
                _ => {
                    if let Some(old) = self.textures[frame.region].take() {
                        gl::DeleteTextures(1, &old.id);
                    }
                    let id = upload_texture(
                        frame.w as u32,
                        frame.h as u32,
                        gl::RGBA,
                        &frame.map[..(frame.w * frame.h * 4) as usize],
                    );
                    self.textures[frame.region] = Some(Tex { id, size });
                }
            }
        }
    }

    /// Draws the panes over a black background, in list order (later panes on
    /// top). Each pane gets its own viewport; drawing clips at the window edge.
    pub fn draw(&self, win: (u32, u32), panes: &[DrawPane]) {
        let win_h = win.1 as i32;
        unsafe {
            gl::Viewport(0, 0, win.0 as i32, win_h);
            gl::ClearColor(0., 0., 0., 1.);
            gl::Clear(gl::COLOR_BUFFER_BIT);
            for pane in panes {
                let Some(tex) = self.textures.get(pane.tex).and_then(Option::as_ref) else {
                    continue;
                };
                let (x, y, w, h) = viewport(win_h, pane.dst, pane.size);
                gl::Viewport(x, y, w, h);
                gl::UseProgram(self.prog);
                gl::ActiveTexture(gl::TEXTURE0);
                gl::BindTexture(gl::TEXTURE_2D, tex.id);
                gl::Uniform4f(self.u_rect, pane.uv[0], pane.uv[1], pane.uv[2], pane.uv[3]);
                gl::DrawArrays(gl::TRIANGLE_STRIP, 0, 4);
                if pane.overlay != 0 {
                    gl::UseProgram(self.ov_prog);
                    gl::ActiveTexture(gl::TEXTURE0);
                    gl::BindTexture(gl::TEXTURE_2D, pane.overlay);
                    gl::Enable(gl::BLEND);
                    gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
                    gl::DrawArrays(gl::TRIANGLE_STRIP, 0, 4);
                    gl::Disable(gl::BLEND);
                }
            }
        }
        self.surf.swap_buffers(&self.ctx).unwrap();
    }

    /// The window stays mapped for the whole session; while nothing is shown it
    /// is black instead of disappearing.
    pub fn draw_black(&self, win: (u32, u32)) {
        unsafe {
            gl::Viewport(0, 0, win.0 as i32, win.1 as i32);
            gl::ClearColor(0., 0., 0., 1.);
            gl::Clear(gl::COLOR_BUFFER_BIT);
        }
        self.surf.swap_buffers(&self.ctx).unwrap();
    }

    /// A control-file pane's `overlay`: absent/`"none"` draws nothing,
    /// `"ruler"` the fixed generated ruler, `"eyezoom"` the per-pane
    /// Toolscreen ruler, anything else a PNG path.
    pub fn pane_overlay(&mut self, pane: &Pane) -> u32 {
        match pane.overlay.as_deref().map(str::trim) {
            None | Some("") | Some("none") => 0,
            Some("ruler") => self.ruler(),
            Some("eyezoom") => self.eyezoom(pane),
            Some(path) => self.png(path),
        }
    }

    fn ruler(&mut self) -> u32 {
        if self.ruler.is_none() {
            self.ruler = Some(generated_overlay());
        }
        self.ruler.unwrap_or(0)
    }

    fn eyezoom(&mut self, pane: &Pane) -> u32 {
        let size = pane.size();
        let key = (
            size[0].max(1) as u32,
            size[1].max(1) as u32,
            pane.src[2].max(1) as u32,
            pane.overlay_width().max(1) as u32,
        );
        if let Some(id) = self.eyezooms.get(&key) {
            return *id;
        }
        let pixels = eyezoom::render(size, pane.src[2], pane.overlay_width());
        let id = upload_texture(key.0, key.1, gl::RGBA, &pixels);
        self.eyezooms.insert(key, id);
        id
    }

    fn png(&mut self, path: &str) -> u32 {
        if let Some(id) = self.pngs.get(path) {
            return *id;
        }
        let id = load_overlay(path);
        self.pngs.insert(path.to_string(), id);
        id
    }
}
