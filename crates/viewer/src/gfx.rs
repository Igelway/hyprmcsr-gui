//! GL side of the viewer: one texture per capture region, one draw call per
//! pane (`gl::Viewport` selects the destination rectangle), nearest-neighbour
//! magnification and an optional overlay per pane.

use std::collections::HashMap;
use std::ffi::CString;
use std::num::NonZeroU32;
use std::time::SystemTime;

use glutin::context::PossiblyCurrentContext;
use glutin::surface::{GlSurface, Surface, WindowSurface};

use crate::capture::Frame;
use crate::control::{Pane, aspect_fit, viewport};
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

#[derive(Clone, Copy)]
struct ImageTex {
    id: u32,
    size: (u32, u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ImageStamp {
    modified: Option<SystemTime>,
    len: u64,
}

fn image_stamp(path: &str) -> Option<ImageStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(ImageStamp {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

struct ImageEntry {
    stamp: Option<ImageStamp>,
    tex: Option<ImageTex>,
}

pub struct Gfx {
    ctx: PossiblyCurrentContext,
    surf: Surface<WindowSurface>,
    prog: u32,
    ov_prog: u32,
    u_rect: i32,
    textures: Vec<Option<Tex>>,
    /// Generated EyeZoom rulers, keyed by target size, source width,
    /// `overlayWidth` and box height; regenerated when any of those changes.
    eyezooms: HashMap<(u32, u32, u32, u32, u32), u32>,
    /// Loaded images keyed by path and file metadata; a changed or newly
    /// appearing/replaced file is reloaded on the next draw.
    images: HashMap<String, ImageEntry>,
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

#[derive(Debug)]
struct DecodedImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

fn decode_image(path: &str) -> Result<DecodedImage, String> {
    let reader = image::ImageReader::open(path)
        .map_err(|err| format!("cannot open image {path:?}: {err}"))?;
    let reader = reader
        .with_guessed_format()
        .map_err(|err| format!("cannot read image {path:?}: {err}"))?;
    if !matches!(
        reader.format(),
        Some(
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::WebP
                | image::ImageFormat::Bmp
        )
    ) {
        let format = reader.format();
        return Err(format!("unsupported image format for {path:?}: {format:?}"));
    }
    let decoded = reader
        .decode()
        .map_err(|err| format!("cannot decode image {path:?}: {err}"))?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err(format!("image {path:?} is empty"));
    }
    Ok(DecodedImage {
        width,
        height,
        pixels: rgba.into_raw(),
    })
}

fn load_image(path: &str) -> Result<ImageTex, String> {
    let decoded = decode_image(path)?;
    Ok(ImageTex {
        id: upload_texture(decoded.width, decoded.height, gl::RGBA, &decoded.pixels),
        size: (decoded.width, decoded.height),
    })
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
            eyezooms: HashMap::new(),
            images: HashMap::new(),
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
    /// top). The optional background image is drawn first, aspect-fit with black
    /// letterbox bars. Each pane gets its own viewport; drawing clips at the
    /// window edge.
    pub fn draw(&self, win: (u32, u32), panes: &[DrawPane], background: Option<(u32, u32, u32)>) {
        let win_h = win.1 as i32;
        unsafe {
            gl::Viewport(0, 0, win.0 as i32, win_h);
            gl::ClearColor(0., 0., 0., 1.);
            gl::Clear(gl::COLOR_BUFFER_BIT);
            if let Some((tex, width, height)) = background {
                let (dst, size) = aspect_fit((width, height), win);
                let (x, y, w, h) = viewport(win_h, dst, size);
                gl::Viewport(x, y, w, h);
                gl::UseProgram(self.ov_prog);
                gl::ActiveTexture(gl::TEXTURE0);
                gl::BindTexture(gl::TEXTURE_2D, tex);
                gl::Disable(gl::BLEND);
                gl::DrawArrays(gl::TRIANGLE_STRIP, 0, 4);
            }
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
    /// `"eyezoom"` the per-pane Toolscreen ruler, anything else an image path.
    pub fn pane_overlay(&mut self, pane: &Pane) -> u32 {
        match pane.overlay.as_deref().map(str::trim) {
            None | Some("") | Some("none") => 0,
            Some("eyezoom") => self.eyezoom(pane),
            Some(path) => self
                .image_texture(path, "overlay")
                .map(|image| image.id)
                .unwrap_or(0),
        }
    }

    fn eyezoom(&mut self, pane: &Pane) -> u32 {
        let size = pane.size();
        let key = (
            size[0].max(1) as u32,
            size[1].max(1) as u32,
            pane.src[2].max(1) as u32,
            pane.overlay_width().max(1) as u32,
            pane.overlay_box_height().max(1) as u32,
        );
        if let Some(id) = self.eyezooms.get(&key) {
            return *id;
        }
        let pixels = eyezoom::render(
            size,
            pane.src[2],
            pane.overlay_width(),
            pane.overlay_box_height(),
        );
        let id = upload_texture(key.0, key.1, gl::RGBA, &pixels);
        self.eyezooms.insert(key, id);
        id
    }

    /// The control file's `background`: absent/blank draws nothing, otherwise
    /// the image is loaded and cached by path plus file metadata. A missing or
    /// broken file is logged once per file state and ignored, never an error.
    pub fn background(&mut self, path: Option<&str>) -> Option<(u32, u32, u32)> {
        let path = path?.trim();
        if path.is_empty() {
            return None;
        }
        self.image_texture(path, "background")
            .map(|image| (image.id, image.size.0, image.size.1))
    }

    fn image_texture(&mut self, path: &str, kind: &str) -> Option<ImageTex> {
        let stamp = image_stamp(path);
        if self
            .images
            .get(path)
            .is_some_and(|entry| entry.stamp == stamp)
        {
            return self.images.get(path).and_then(|entry| entry.tex);
        }
        let tex = match load_image(path) {
            Ok(image) => Some(image),
            Err(err) => {
                eprintln!("projector: ignoring {kind} image {path:?}: {err}");
                None
            }
        };
        if let Some(old) = self.images.get(path).and_then(|entry| entry.tex) {
            unsafe {
                gl::DeleteTextures(1, &old.id);
            }
        }
        self.images
            .insert(path.to_string(), ImageEntry { stamp, tex });
        tex
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use image::{DynamicImage, ImageFormat, Rgb, RgbImage};

    use super::decode_image;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn temp_path(extension: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "hyprmcsr-gfx-{}-{}.{extension}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn decode_image_accepts_png_jpeg_webp_and_bmp() {
        let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(2, 3, Rgb([10, 20, 30])));
        for (format, extension) in [
            (ImageFormat::Png, "png"),
            (ImageFormat::Jpeg, "jpg"),
            (ImageFormat::WebP, "webp"),
            (ImageFormat::Bmp, "bmp"),
        ] {
            let path = temp_path(extension);
            image
                .save_with_format(&path, format)
                .unwrap_or_else(|err| panic!("{extension}: {err}"));
            let decoded = decode_image(path.to_str().expect("utf8 temp path"))
                .unwrap_or_else(|err| panic!("{extension}: {err}"));
            assert_eq!((decoded.width, decoded.height), (2, 3), "{extension}");
            assert_eq!(decoded.pixels.len(), 2 * 3 * 4, "{extension}");
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn decode_image_rejects_gif() {
        let path = temp_path("gif");
        let gif = [
            71, 73, 70, 56, 57, 97, 1, 0, 1, 0, 128, 0, 0, 0, 0, 0, 255, 255, 255, 33, 249, 4, 1,
            0, 0, 0, 0, 44, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 1, 68, 0, 59,
        ];
        std::fs::write(&path, gif).expect("write gif");
        let err =
            decode_image(path.to_str().expect("utf8 temp path")).expect_err("GIF must be rejected");
        assert!(err.contains("unsupported"), "{err}");
        let _ = std::fs::remove_file(path);
    }
}
