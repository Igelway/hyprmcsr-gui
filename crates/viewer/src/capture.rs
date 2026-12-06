//! Capture threads: one Wayland connection and one `wlr-screencopy` loop per
//! region. The legacy viewer captures one centred region, the projector one
//! region per pane group; both go through [`Target`].

use std::ffi::CString;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use memmap2::MmapMut;
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use winit::event_loop::EventLoopProxy;

use crate::control::Rect;

/// A captured frame, shared with the GL thread. The map stays valid until the
/// capture thread reuses the buffer, which happens only after this frame was
/// acknowledged.
pub struct Frame {
    /// Distinguishes the threads of one capture set from a previous one, so a
    /// frame that was in flight while the regions changed is dropped.
    pub generation: u64,
    pub region: usize,
    pub map: Arc<MmapMut>,
    pub w: i32,
    pub h: i32,
}

/// What a capture thread should capture.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A `w`x`h` region centred on the output (the legacy viewer's crop; it
    /// follows window resizes).
    Centred(u32, u32),
    /// An explicit rectangle in output pixels, optionally with the pointer.
    Rect { rect: Rect, cursor: bool },
}

/// The capture rectangle on an output of `output` pixels, clamped to it.
/// Returns `(x, y, w, h, overlay_cursor)`.
pub fn place(target: &Target, output: (i32, i32)) -> (i32, i32, i32, i32, bool) {
    let (ow, oh) = (output.0.max(1), output.1.max(1));
    match target {
        Target::Centred(w, h) => {
            let cw = (*w as i32).clamp(1, ow);
            let ch = (*h as i32).clamp(1, oh);
            ((ow - cw) / 2, (oh - ch) / 2, cw, ch, false)
        }
        Target::Rect { rect, cursor } => {
            let cw = rect.w.clamp(1, ow);
            let ch = rect.h.clamp(1, oh);
            let x = rect.x.clamp(0, (ow - cw).max(0));
            let y = rect.y.clamp(0, (oh - ch).max(0));
            (x, y, cw, ch, *cursor)
        }
    }
}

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

    fn output_names(&self) -> Vec<&str> {
        self.outputs
            .iter()
            .filter_map(|o| o.name.as_deref())
            .collect()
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

/// Capture loop: wait for a target from the viewer, then repeatedly capture it.
/// The first capture of every region uses plain `copy` (always yields a frame);
/// steady state uses `copy_with_damage`, so frames arrive only when the content
/// changes. A capture output that does not exist yet (the headless output is
/// created on the first Boat Eye switch) is retried instead of exiting.
pub fn run(
    proxy: EventLoopProxy<Frame>,
    output_name: String,
    generation: u64,
    region: usize,
    targets: Receiver<Target>,
    ack_rx: Receiver<()>,
) {
    let mut target = match targets.recv() {
        Ok(target) => target,
        Err(_) => return,
    };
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
    let mut announced_missing = false;
    while state.output_by_name(&output_name).is_none() {
        if !announced_missing {
            eprintln!(
                "capture output {output_name:?} not found yet; available: {:?}",
                state.output_names()
            );
            announced_missing = true;
        }
        // Pick up an output that was created after the connection was opened.
        if queue.roundtrip(&mut state).is_err() {
            eprintln!("Wayland roundtrip failed while waiting for {output_name:?}");
            return;
        }
        if state.output_by_name(&output_name).is_some() {
            break;
        }
        match targets.recv_timeout(Duration::from_millis(250)) {
            Ok(next) => target = next,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
    let output = state.output_by_name(&output_name).cloned().unwrap();
    if output.scale != 1 {
        eprintln!(
            "warning: capture output {} has scale {}; the capture region assumes scale 1",
            output_name, output.scale
        );
    }
    eprintln!("capturing {output_name:?} (damage-driven)");

    let mut buffer: Option<Buffer> = None;
    let mut first_of_region = true;
    loop {
        if let Ok(next) = targets.try_recv() {
            if next != target {
                target = next;
                first_of_region = true;
            }
        }
        let Some((ow, oh)) = output.size else {
            eprintln!("capture output {output_name:?} has no current mode");
            std::process::exit(1);
        };
        let (rx, ry, cw, ch, cursor) = place(&target, (ow, oh));

        state.pending = None;
        state.buffer_done = false;
        state.ready = false;
        state.failed = false;
        let frame =
            manager.capture_output_region(cursor as i32, &output.proxy, rx, ry, cw, ch, &qh, ());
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
            generation,
            region,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn a_centred_crop_is_centred_and_clamped() {
        assert_eq!(
            place(&Target::Centred(60, 540), (1920, 1080)),
            (930, 270, 60, 540, false)
        );
        // Larger than the output: clamp to the whole output.
        assert_eq!(
            place(&Target::Centred(4000, 4000), (1920, 1080)),
            (0, 0, 1920, 1080, false)
        );
    }

    #[test]
    fn an_explicit_region_keeps_its_position() {
        assert_eq!(
            place(
                &Target::Rect {
                    rect: rect(0, 7652, 384, 1080),
                    cursor: true
                },
                (384, 16384)
            ),
            (0, 7652, 384, 1080, true)
        );
        // Stale control file: clamp into the output instead of failing.
        assert_eq!(
            place(
                &Target::Rect {
                    rect: rect(300, 16000, 384, 1080),
                    cursor: false
                },
                (384, 16384)
            ),
            (0, 15304, 384, 1080, false)
        );
    }
}
