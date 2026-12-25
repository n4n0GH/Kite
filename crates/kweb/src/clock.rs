//! (kweb) The frame clock: when a view starts its next frame (animations, scrolling
//! that the renderer does, `requestAnimationFrame`).
//!
//! Servo's own clock ticks 120 times a second whatever the screen: on a 60 Hz screen
//! every animation was worked out and drawn twice for each frame shown, which cost
//! twice what Chromium does for a spinner (measured 2026-12-13); on a faster screen it
//! moved less smoothly than the screen could show. Here each view ticks at the rate of
//! the screen it is shown on (`View::set_frame_rate`, from the window; 60 until told),
//! as Chromium and Firefox do, or at most at a rate the user chose
//! (`set_frame_rate_cap`). The ticks are counted from one start for all views, so that
//! a view's frames come evenly, each a whole period after the last, however long the
//! work for one took.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use euclid::default::Size2D as UntypedSize2D;
use gleam::gl::Gl;
use servo::DeviceIntRect;
use servo::{RefreshDriver, RenderingContext, RgbaImage};
use surfman::{Adapter, Connection, Surface, SurfaceTexture};

use crate::Shared;

/// The most frames a second any view has, in thousandths of a hertz; 0: no limit.
static CAP: AtomicU32 = AtomicU32::new(0);

/// See [`crate::set_frame_rate_cap`].
pub(crate) fn set_cap(hz: Option<f64>) {
    CAP.store(hz.map_or(0, millihertz), Ordering::Relaxed);
}

pub(crate) fn millihertz(hz: f64) -> u32 {
    if hz.is_finite() && hz > 0. {
        (hz * 1000.).round().min(1_000_000.) as u32
    } else {
        0
    }
}

/// The period of a view's frames: its screen's (60 Hz until told), within the cap, and
/// never more than 500 a second nor fewer than 10.
fn period(shared: &Shared) -> Duration {
    let mut rate = match shared.frame_rate.load(Ordering::Relaxed) {
        0 => 60_000,
        rate => rate,
    };
    let cap = CAP.load(Ordering::Relaxed);
    if cap != 0 {
        rate = rate.min(cap);
    }
    let rate = rate.clamp(10_000, 500_000);
    Duration::from_nanos(1_000_000_000_000 / rate as u64)
}

/// The next tick of a clock of this period, counted from one start for all.
fn next_tick(period: Duration) -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = *START.get_or_init(Instant::now);
    let since = Instant::now().saturating_duration_since(start).as_nanos();
    let period_ns = period.as_nanos().max(1);
    start + Duration::from_nanos(((since / period_ns + 1) * period_ns) as u64)
}

type Callback = Box<dyn Fn() + Send + 'static>;

/// The one thread that calls the views' callbacks at their ticks.
fn timer() -> &'static Mutex<Sender<(Instant, Callback)>> {
    static TIMER: OnceLock<Mutex<Sender<(Instant, Callback)>>> = OnceLock::new();
    TIMER.get_or_init(|| {
        let (sender, receiver) = channel();
        std::thread::Builder::new().name("kweb:clock".into()).spawn(move || run_timer(receiver)).expect("the frame clock's thread");
        Mutex::new(sender)
    })
}

fn run_timer(receiver: Receiver<(Instant, Callback)>) {
    let mut sequence = 0u64;
    let mut due: BinaryHeap<Reverse<(Instant, u64)>> = BinaryHeap::new();
    let mut callbacks: std::collections::HashMap<u64, Callback> = Default::default();
    loop {
        let message = match due.peek() {
            Some(Reverse((at, _))) => match receiver.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match receiver.recv() {
                Ok(message) => Some(message),
                Err(_) => return,
            },
        };
        if let Some((at, callback)) = message {
            sequence += 1;
            due.push(Reverse((at, sequence)));
            callbacks.insert(sequence, callback);
        }
        let now = Instant::now();
        while let Some(Reverse((at, id))) = due.peek().copied() {
            if at > now {
                break;
            }
            due.pop();
            if let Some(callback) = callbacks.remove(&id) {
                callback();
            }
        }
    }
}

/// A view's frame clock.
pub(crate) struct FrameClock {
    shared: Arc<Shared>,
}

impl RefreshDriver for FrameClock {
    fn observe_next_frame(&self, start_frame_callback: Callback) {
        let at = next_tick(period(&self.shared));
        let _ = timer().lock().unwrap_or_else(|e| e.into_inner()).send((at, start_frame_callback));
    }
}

/// A view's rendering context with kweb's frame clock: the context itself (on the
/// graphics card or Servo's on the CPU) does the rest.
pub(crate) struct Clocked {
    inner: Rc<dyn RenderingContext>,
    clock: Rc<FrameClock>,
}

impl Clocked {
    pub(crate) fn wrap(inner: Rc<dyn RenderingContext>, shared: Arc<Shared>) -> Rc<dyn RenderingContext> {
        Rc::new(Self { inner, clock: Rc::new(FrameClock { shared }) })
    }
}

impl RenderingContext for Clocked {
    fn prepare_for_rendering(&self) {
        self.inner.prepare_for_rendering()
    }

    fn read_to_image(&self, source_rectangle: DeviceIntRect) -> Option<RgbaImage> {
        self.inner.read_to_image(source_rectangle)
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.inner.size()
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        self.inner.resize(size)
    }

    fn present(&self) {
        self.inner.present()
    }

    fn make_current(&self) -> Result<(), surfman::Error> {
        self.inner.make_current()
    }

    fn gleam_gl_api(&self) -> Rc<dyn Gl> {
        self.inner.gleam_gl_api()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.inner.glow_gl_api()
    }

    fn create_texture(&self, surface: Surface) -> Option<(SurfaceTexture, u32, UntypedSize2D<i32>)> {
        self.inner.create_texture(surface)
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        self.inner.destroy_texture(surface_texture)
    }

    fn connection(&self) -> Option<Connection> {
        self.inner.connection()
    }

    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        Some(self.clock.clone())
    }

    /// What WebGL draws with: the graphics card, also for a view that is painted on the CPU
    /// (on X11, say), whose own adapter is a software one.
    fn adapter(&self) -> Option<Adapter> {
        self.inner.connection()?.create_adapter().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_screens_rate_within_the_cap() {
        let shared = Shared::new(1);
        assert_eq!(period(&shared), Duration::from_nanos(16_666_666), "60 a second until told");
        shared.frame_rate.store(millihertz(144.0), Ordering::Relaxed);
        assert_eq!(period(&shared), Duration::from_nanos(6_944_444));
        set_cap(Some(60.));
        assert_eq!(period(&shared), Duration::from_nanos(16_666_666), "capped at 60");
        set_cap(None);
        shared.frame_rate.store(millihertz(f64::NAN), Ordering::Relaxed);
        assert_eq!(period(&shared), Duration::from_nanos(16_666_666), "a rate that makes no sense: 60");
        let tick = next_tick(Duration::from_millis(10));
        let ahead = tick.saturating_duration_since(Instant::now());
        assert!(ahead <= Duration::from_millis(10), "the next tick is within one period");
    }
}
