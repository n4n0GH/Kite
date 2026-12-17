//! Painting on the graphics card.
//!
//! Servo draws a page with WebRender into a rendering context. kweb's first one was
//! Servo's `SoftwareRenderingContext`: WebRender drew on the CPU (Mesa's llvmpipe), and
//! each picture was read back and copied to Kite's window. A page with many blended or
//! blurred layers (thelibre.news) could not be drawn fast enough while it moved.
//!
//! [`GpuContext`] draws on the graphics card, into framebuffers of its own (a texture
//! each, with a depth and stencil buffer), taken in turn. How the picture reaches the
//! window depends on what Kite's window draws with:
//!
//! - **Shared** ([`QtShare`]): Kite's window draws with OpenGL on EGL (Wayland). The
//!   context is made on Kite's EGL display and shares its objects with Qt's global share
//!   context, so Qt draws the texture itself: no copy at all. The texture is handed over
//!   with a fence ([`SharedFrame`]); Qt waits for it on the graphics card, and gives the
//!   texture back when it draws a newer one.
//! - **Read back**: anything else (X11 with GLX, a failure to share). The context is on a
//!   display of its own, and the picture is read back after each frame as before: the
//!   drawing itself is still the graphics card's.
//!
//! When no context can be made on the graphics card at all, kweb keeps Servo's software
//! context (see `engine::new_context`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use dpi::PhysicalSize;
use euclid::default::Size2D as UntypedSize2D;
use gleam::gl::{self, Gl};
use servo::DeviceIntRect;
use servo::{RenderingContext, RgbaImage};
use surfman::{Connection, Context, ContextAttributeFlags, ContextAttributes, Device, GLApi, GLVersion, Surface, SurfaceTexture};

/// Kite's EGL display and Qt's global share context, as Qt made them, for a context that
/// shares textures with Qt's window (see the module's notes). Both are pointers that live
/// as long as Kite's application does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QtShare {
    pub egl_display: usize,
    pub egl_context: usize,
}

/// A picture drawn on the graphics card, for Qt to draw from (shared mode): the texture,
/// its size, and a fence (a `GLsync`) that is signalled when the drawing is done.
#[derive(Clone, Copy, Debug)]
pub struct SharedFrame {
    pub texture: u32,
    pub width: u32,
    pub height: u32,
    pub fence: usize,
}

/// What goes between the engine's thread and Qt's render thread (shared mode).
#[derive(Default)]
pub struct Handoff {
    inner: Mutex<HandoffInner>,
}

#[derive(Default)]
struct HandoffInner {
    /// The newest picture, not yet taken by Qt.
    newest: Option<SharedFrame>,
    /// The picture Qt draws now: its texture is not drawn into.
    shown: Option<u32>,
    /// Textures Qt is done with, each with a fence (a `GLsync`, 0 for none) after which
    /// the graphics card no longer reads it.
    released: Vec<(u32, usize)>,
    /// Pictures made and dropped unseen (a newer one came first): free again at once.
    unseen: Vec<(u32, usize)>,
}

impl Handoff {
    /// (Engine) A new picture; one Qt had not taken yet is free again.
    fn publish(&self, frame: SharedFrame) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = inner.newest.replace(frame) {
            inner.unseen.push((old.texture, old.fence));
        }
    }

    /// (Qt's render thread) The newest picture, to be drawn now. The one drawn before
    /// is given back with `release_fence`, a fence made after the last frame that drew it.
    pub fn take(&self, release_fence: usize) -> Option<SharedFrame> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let frame = inner.newest.take()?;
        match inner.shown.replace(frame.texture) {
            Some(previous) => inner.released.push((previous, release_fence)),
            // (A fence with no texture to give back is still the engine's to delete.)
            None if release_fence != 0 => inner.released.push((0, release_fence)),
            None => {}
        }
        Some(frame)
    }

    /// (Engine) A texture that may be drawn into, and the fence to wait for first.
    fn free_texture(&self) -> Option<(u32, usize)> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.unseen.pop().or_else(|| inner.released.pop())
    }

    /// (Engine) Whether a texture is with Qt (handed over and not given back).
    fn is_with_qt(&self, texture: u32) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.shown == Some(texture) || inner.newest.is_some_and(|frame| frame.texture == texture)
    }
}

/// One framebuffer drawn into.
struct Target {
    framebuffer: u32,
    texture: u32,
    depth_stencil: u32,
    size: PhysicalSize<u32>,
}

/// A rendering context on the graphics card. See the module's notes.
pub struct GpuContext {
    gleam: Rc<dyn Gl>,
    glow: Arc<glow::Context>,
    device: RefCell<Device>,
    context: RefCell<Context>,
    size: Cell<PhysicalSize<u32>>,
    /// All framebuffers made; at most three for a size.
    targets: RefCell<Vec<Target>>,
    /// The one drawn into last (read back from, or handed over).
    current: Cell<Option<usize>>,
    /// Shared mode: the exchange with Qt.
    handoff: Option<Arc<Handoff>>,
    /// Shared mode: the EGL display and the context made here (surfman only wraps it).
    own_egl_context: Option<(usize, usize)>,
}

impl GpuContext {
    /// A context sharing with Qt's (`share`), or on a display of its own (`None`).
    pub fn new(size: PhysicalSize<u32>, share: Option<QtShare>) -> Result<GpuContext, surfman::Error> {
        let size = PhysicalSize::new(size.width.max(1), size.height.max(1));
        let flags = ContextAttributeFlags::ALPHA | ContextAttributeFlags::DEPTH | ContextAttributeFlags::STENCIL;
        let attributes = |api: GLApi| ContextAttributes {
            flags,
            version: match api {
                GLApi::GLES => GLVersion { major: 3, minor: 0 },
                GLApi::GL => GLVersion { major: 3, minor: 2 },
            },
        };
        let shared = share.is_some();
        let mut own_egl_context: Option<(usize, usize)> = None;
        // (surfman sets LIBGL_ALWAYS_SOFTWARE and DRI_PRIME for the whole process when it
        // makes a descriptor: they are put back as they were, for Qt and QtWebEngine.)
        let (device, mut context, gl_api) = match share {
            // On Kite's own display (Wayland's backend of surfman: its general one cannot
            // take a context made elsewhere), sharing with Qt's context, then wrapped as
            // surfman's general types, which Servo's interface wants.
            // (The context is made here with EGL itself: surfman can share only with a
            // context of its own, and wrap only one that is current on this thread, which
            // Qt's is not. surfman then wraps this one; it is destroyed in `drop`.)
            // SAFETY: Qt's EGL display and context (`QtShare`), alive while Kite runs; the
            // context made from them is destroyed once, on every way out below or in `drop`.
            Some(share) => unsafe {
                use surfman::wayland::{connection, context};
                let wayland = connection::Connection::from_native_connection(connection::NativeConnection(share.egl_display as _))?;
                let device = wayland.create_device(&wayland.create_adapter()?)?;
                let api = wayland.gl_api();
                let native = egl::create_shared_context(share).ok_or(surfman::Error::ContextCreationFailed(surfman::WindowingApiError::Failed))?;
                if !egl::make_current(share.egl_display, native) {
                    egl::destroy_context(share.egl_display, native);
                    return Err(surfman::Error::MakeCurrentFailed(surfman::WindowingApiError::Failed));
                }
                let wrapped = device.create_context_from_native_context(context::NativeContext {
                    egl_context: native as _,
                    egl_read_surface: std::ptr::null_mut(),
                    egl_draw_surface: std::ptr::null_mut(),
                });
                let wrapped = match wrapped {
                    Ok(wrapped) => wrapped,
                    Err(error) => {
                        egl::destroy_context(share.egl_display, native);
                        return Err(error);
                    }
                };
                own_egl_context = Some((share.egl_display, native));
                (Device::Default(surfman::multi::device::Device::Default(device)), Context::Default(surfman::multi::context::Context::Default(wrapped)), api)
            },
            None => {
                let connection = Connection::new()?;
                let device = connection.create_device(&connection.create_adapter()?)?;
                let api = connection.gl_api();
                let descriptor = with_environment_kept(|| device.create_context_descriptor(&attributes(api)))?;
                let context = device.create_context(&descriptor, None)?;
                (device, context, api)
            }
        };
        if let Err(error) = device.make_context_current(&context) {
            let _ = device.destroy_context(&mut context);
            if let Some((display, native)) = own_egl_context {
                egl::destroy_context(display, native);
            }
            return Err(error);
        }
        let gleam: Rc<dyn Gl> = match gl_api {
            // SAFETY: the context is current on this thread (just above), and the
            // functions are looked up by name in it.
            GLApi::GL => unsafe { gl::GlFns::load_with(|name| device.get_proc_address(&context, name)) },
            // SAFETY: as above.
            GLApi::GLES => unsafe { gl::GlesFns::load_with(|name| device.get_proc_address(&context, name)) },
        };
        // SAFETY: as above: the context is current, its functions looked up in it.
        let glow = Arc::new(unsafe { glow::Context::from_loader_function(|name| device.get_proc_address(&context, name)) });
        let renderer = gleam.get_string(gl::RENDERER);
        // A context that would draw on the CPU after all is no gain.
        let software = renderer.to_ascii_lowercase().contains("llvmpipe") || renderer.to_ascii_lowercase().contains("softpipe");
        if software && std::env::var_os("KWEB_GPU_SOFTWARE").is_none() {
            let _ = device.destroy_context(&mut context);
            if let Some((display, native)) = own_egl_context {
                egl::destroy_context(display, native);
            }
            return Err(surfman::Error::NoAdapterFound);
        }
        log::info!("kweb: painting on {renderer}{}", if shared { ", shared with the window" } else { "" });
        Ok(GpuContext {
            gleam,
            glow,
            device: RefCell::new(device),
            context: RefCell::new(context),
            size: Cell::new(size),
            targets: RefCell::new(vec![]),
            current: Cell::new(None),
            handoff: shared.then(|| Arc::new(Handoff::default())),
            own_egl_context,
        })
    }

    /// The exchange with Qt, in shared mode.
    pub fn handoff(&self) -> Option<Arc<Handoff>> {
        self.handoff.clone()
    }

    /// A framebuffer of the current size that may be drawn into now.
    fn target_to_draw(&self) -> usize {
        let gl = &self.gleam;
        let size = self.size.get();
        let mut targets = self.targets.borrow_mut();
        // Framebuffers of another size go (unless Qt draws one still).
        let mut index = 0;
        while index < targets.len() {
            let target = &targets[index];
            let with_qt = self.handoff.as_ref().is_some_and(|handoff| handoff.is_with_qt(target.texture));
            if target.size != size && !with_qt {
                let target = targets.remove(index);
                gl.delete_framebuffers(&[target.framebuffer]);
                gl.delete_textures(&[target.texture]);
                gl.delete_renderbuffers(&[target.depth_stencil]);
                if self.current.get() == Some(index) {
                    self.current.set(None);
                }
                continue;
            }
            index += 1;
        }

        let pick = match &self.handoff {
            // Read back: the one after the last drawn, or a new one.
            None => {
                let next = self.current.get().map_or(0, |current| (current + 1) % 2);
                (next < targets.len() && targets[next].size == size).then_some(next)
            }
            // Shared: one Qt gave back (waiting for Qt to be done with it on the card), or
            // one it never had.
            Some(handoff) => {
                // (Each fence given back is waited for and deleted, also that of a
                // texture gone since, with a framebuffer of another size.)
                let handed_back = std::iter::from_fn(|| handoff.free_texture()).find_map(|(texture, fence)| {
                    if fence != 0 {
                        gl.wait_sync(fence as gl::GLsync, 0, gl::TIMEOUT_IGNORED);
                        gl.delete_sync(fence as gl::GLsync);
                    }
                    targets.iter().position(|target| target.texture == texture && target.size == size)
                });
                handed_back.or_else(|| {
                    targets.iter().position(|target| {
                        target.size == size
                            && !handoff.is_with_qt(target.texture)
                            && Some(target.texture) != self.current.get().map(|current| targets[current].texture)
                    })
                })
            }
        };
        if let Some(index) = pick {
            return index;
        }
        targets.push(make_target(gl, size));
        targets.len() - 1
    }
}

fn make_target(gl: &Rc<dyn Gl>, size: PhysicalSize<u32>) -> Target {
    let (width, height) = (size.width as i32, size.height as i32);
    let texture = gl.gen_textures(1)[0];
    gl.bind_texture(gl::TEXTURE_2D, texture);
    gl.tex_image_2d(gl::TEXTURE_2D, 0, gl::RGBA8 as i32, width, height, 0, gl::RGBA, gl::UNSIGNED_BYTE, None);
    gl.tex_parameter_i(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR as i32);
    gl.tex_parameter_i(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::LINEAR as i32);
    gl.tex_parameter_i(gl::TEXTURE_2D, gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE as i32);
    gl.tex_parameter_i(gl::TEXTURE_2D, gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE as i32);
    gl.bind_texture(gl::TEXTURE_2D, 0);
    let depth_stencil = gl.gen_renderbuffers(1)[0];
    gl.bind_renderbuffer(gl::RENDERBUFFER, depth_stencil);
    gl.renderbuffer_storage(gl::RENDERBUFFER, gl::DEPTH24_STENCIL8, width, height);
    gl.bind_renderbuffer(gl::RENDERBUFFER, 0);
    let framebuffer = gl.gen_framebuffers(1)[0];
    gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
    gl.framebuffer_texture_2d(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::TEXTURE_2D, texture, 0);
    gl.framebuffer_renderbuffer(gl::FRAMEBUFFER, gl::DEPTH_STENCIL_ATTACHMENT, gl::RENDERBUFFER, depth_stencil);
    Target { framebuffer, texture, depth_stencil, size }
}

/// Runs `make` with LIBGL_ALWAYS_SOFTWARE and DRI_PRIME put back as they were afterwards.
/// (surfman sets them for the whole process when it makes a context descriptor; what
/// opens a display later, QtWebEngine started late, would follow them: see
/// `with_graphics_environment_kept` in servo-webgl for what that looked like.)
pub(crate) fn with_environment_kept<T>(make: impl FnOnce() -> T) -> T {
    const KEPT: [&str; 2] = ["LIBGL_ALWAYS_SOFTWARE", "DRI_PRIME"];
    let before: Vec<Option<std::ffi::OsString>> = KEPT.iter().map(std::env::var_os).collect();
    let made = make();
    for (name, value) in KEPT.iter().zip(before) {
        // SAFETY: (as surfman's own setting) changed here only, on the engine's thread,
        // while Kite's other threads do not read these.
        unsafe {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
    made
}

impl Drop for GpuContext {
    fn drop(&mut self) {
        let _ = self.make_current();
        for target in self.targets.borrow_mut().drain(..) {
            self.gleam.delete_framebuffers(&[target.framebuffer]);
            self.gleam.delete_textures(&[target.texture]);
            self.gleam.delete_renderbuffers(&[target.depth_stencil]);
        }
        let device = self.device.borrow();
        let _ = device.destroy_context(&mut self.context.borrow_mut());
        if let Some((display, native)) = self.own_egl_context {
            egl::destroy_context(display, native);
        }
    }
}

/// The few EGL calls made here directly (libEGL is linked by surfman already).
mod egl {
    use std::ffi::c_void;

    use super::QtShare;

    type Display = *mut c_void;
    type Context = *mut c_void;
    type Config = *mut c_void;

    const EGL_CONFIG_ID: i32 = 0x3028;
    const EGL_NONE: i32 = 0x3038;
    const EGL_OPENGL_API: u32 = 0x30A2;
    const EGL_CONTEXT_MAJOR_VERSION: i32 = 0x3098;
    const EGL_CONTEXT_MINOR_VERSION: i32 = 0x30FB;

    #[link(name = "EGL")]
    unsafe extern "C" {
        fn eglQueryContext(display: Display, context: Context, attribute: i32, value: *mut i32) -> u32;
        fn eglChooseConfig(display: Display, attributes: *const i32, configs: *mut Config, size: i32, count: *mut i32) -> u32;
        fn eglBindAPI(api: u32) -> u32;
        fn eglQueryAPI() -> u32;
        fn eglCreateContext(display: Display, config: Config, share: Context, attributes: *const i32) -> Context;
        fn eglDestroyContext(display: Display, context: Context) -> u32;
        fn eglMakeCurrent(display: Display, draw: *mut c_void, read: *mut c_void, context: Context) -> u32;
    }

    /// A desktop OpenGL context with the config of Qt's, sharing its objects.
    pub(super) fn create_shared_context(share: QtShare) -> Option<usize> {
        let display = share.egl_display as Display;
        let qt = share.egl_context as Context;
        // SAFETY: Qt's EGL display and context, alive while Kite runs; the attribute lists
        // end with EGL_NONE and the answers are this frame's locals; the bound API is put
        // back as it was.
        unsafe {
            let mut config_id = 0;
            if eglQueryContext(display, qt, EGL_CONFIG_ID, &mut config_id) == 0 {
                return None;
            }
            let attributes = [EGL_CONFIG_ID, config_id, EGL_NONE];
            let mut config: Config = std::ptr::null_mut();
            let mut count = 0;
            if eglChooseConfig(display, attributes.as_ptr(), &mut config, 1, &mut count) == 0 || count < 1 {
                return None;
            }
            let api = eglQueryAPI();
            eglBindAPI(EGL_OPENGL_API);
            // (3.2 as Servo asks for; Mesa gives the highest it has, in Qt's profile.)
            let attributes = [EGL_CONTEXT_MAJOR_VERSION, 3, EGL_CONTEXT_MINOR_VERSION, 2, EGL_NONE];
            let mut context = eglCreateContext(display, config, qt, attributes.as_ptr());
            if context.is_null() {
                context = eglCreateContext(display, config, qt, [EGL_NONE].as_ptr());
            }
            eglBindAPI(api);
            (!context.is_null()).then_some(context as usize)
        }
    }

    pub(super) fn make_current(display: usize, context: usize) -> bool {
        // SAFETY: an EGL display and context of `create_shared_context`, not yet destroyed.
        unsafe { eglMakeCurrent(display as Display, std::ptr::null_mut(), std::ptr::null_mut(), context as Context) != 0 }
    }

    pub(super) fn destroy_context(display: usize, context: usize) {
        // SAFETY: an EGL display and context of `create_shared_context`, destroyed once.
        unsafe {
            eglDestroyContext(display as Display, context as Context);
        }
    }
}

impl RenderingContext for GpuContext {
    fn prepare_for_rendering(&self) {
        let index = self.target_to_draw();
        self.current.set(Some(index));
        let framebuffer = self.targets.borrow()[index].framebuffer;
        self.gleam.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
    }

    fn read_to_image(&self, source: DeviceIntRect) -> Option<RgbaImage> {
        let framebuffer = self.targets.borrow().get(self.current.get()?)?.framebuffer;
        let gl = &self.gleam;
        gl.bind_framebuffer(gl::FRAMEBUFFER, framebuffer);
        gl.bind_vertex_array(0);
        let mut pixels = gl.read_pixels(source.min.x, source.min.y, source.width(), source.height(), gl::RGBA, gl::UNSIGNED_BYTE);
        // (GL's rows go up.)
        let (width, height) = (source.width() as usize, source.height() as usize);
        let stride = width * 4;
        for y in 0..height / 2 {
            let (top, bottom) = pixels.split_at_mut((height - y - 1) * stride);
            top[y * stride..(y + 1) * stride].swap_with_slice(&mut bottom[..stride]);
        }
        RgbaImage::from_raw(width as u32, height as u32, pixels)
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.size.get()
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        self.size.set(PhysicalSize::new(size.width.max(1), size.height.max(1)));
    }

    fn present(&self) {
        // Shared: the picture goes to Qt with a fence; the commands are sent on.
        let Some(handoff) = &self.handoff else {
            return;
        };
        let Some(index) = self.current.get() else {
            return;
        };
        let (texture, size) = {
            let targets = self.targets.borrow();
            (targets[index].texture, targets[index].size)
        };
        let fence = self.gleam.fence_sync(gl::SYNC_GPU_COMMANDS_COMPLETE, 0);
        self.gleam.flush();
        handoff.publish(SharedFrame { texture, width: size.width, height: size.height, fence: fence as usize });
    }

    fn make_current(&self) -> Result<(), surfman::Error> {
        self.device.borrow().make_context_current(&self.context.borrow())
    }

    fn gleam_gl_api(&self) -> Rc<dyn Gl> {
        self.gleam.clone()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.glow.clone()
    }

    fn create_texture(&self, surface: Surface) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        let size = device.surface_info(&surface).size;
        let surface_texture = device.create_surface_texture(&mut context, surface).ok()?;
        let texture = device.surface_texture_object(&surface_texture).map(|texture| texture.0.get()).unwrap_or(0);
        Some((surface_texture, texture, size))
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        let device = self.device.borrow();
        let mut context = self.context.borrow_mut();
        device.destroy_surface_texture(&mut context, surface_texture).map_err(|(error, _)| error).ok()
    }

    fn connection(&self) -> Option<Connection> {
        Some(self.device.borrow().connection())
    }
}
