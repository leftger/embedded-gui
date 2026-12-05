//! Optional Embassy integration helpers (feature `embassy`).
//!
//! Provides ISR-safe DMA transfer signaling ([`EmbassyTransferSignal`] /
//! [`EmbassyWaitTransfer`]), monotonic frame timing ([`FrameClock`] / [`FramePacer`]),
//! and ready-made synchronization aliases ([`InputChannel`], [`UiSignal`]) for
//! Embassy async tasks.
//!
//! For single-buffer / scratch-buffer SPI and I2C panels, pair [`FramePacer`]
//! with [`GuiContext::render_dirty_buffered_async`](crate::GuiContext::render_dirty_buffered_async).

use core::future::{Future, poll_fn};
use core::pin::Pin;
use core::task::{Context, Poll};

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use embedded_graphics_core::pixelcolor::Rgb565;
use embedded_graphics_framebuf::{FrameBuf, backends::DMACapableFrameBufferBackend};

use crate::completion::CompletionSlot;
use crate::display_backend::{AsyncDmaTransfer, DmaTransfer};
use crate::input::InputEvent;

/// Ready-to-use Embassy channel for forwarding [`InputEvent`]s from GPIO/touch/encoder
/// tasks into the UI task.
pub type InputChannel<const N: usize = 8> = Channel<CriticalSectionRawMutex, InputEvent, N>;

/// Ready-to-use Embassy signal for waking the UI task when application state changes.
pub type UiSignal<T = ()> = Signal<CriticalSectionRawMutex, T>;

/// ISR-safe completion signal for async DMA transfers under Embassy.
///
/// Declare as a `static` and pass a reference to [`EmbassyWaitTransfer::new`].
/// Call [`signal`](Self::signal) from your DMA interrupt handler (`&self` requires
/// no mutable borrow, even while [`SwapChain`](crate::SwapChain) owns the transfer).
pub struct EmbassyTransferSignal {
    slot: CompletionSlot,
}

impl EmbassyTransferSignal {
    /// Create a cleared transfer signal.
    pub const fn new() -> Self {
        Self {
            slot: CompletionSlot::new(),
        }
    }

    /// Clear the signal before starting a DMA transfer.
    pub fn reset(&self) {
        self.slot.reset();
    }

    /// Mark the DMA transfer complete and wake any awaiting task.
    ///
    /// Safe to call from an interrupt handler.
    pub fn signal(&self) {
        self.slot.signal();
    }

    /// Returns `true` if [`signal`](Self::signal) has been called since the last [`reset`](Self::reset).
    pub fn is_signaled(&self) -> bool {
        self.slot.is_signaled()
    }

    /// Asynchronously wait until [`signal`](Self::signal) is called.
    pub async fn wait(&self) {
        poll_fn(|cx| self.slot.poll_wait(cx)).await;
    }
}

impl Default for EmbassyTransferSignal {
    fn default() -> Self {
        Self::new()
    }
}

/// DMA transfer token backed by a `'static` [`EmbassyTransferSignal`].
pub struct EmbassyWaitTransfer<FB>
where
    FB: DMACapableFrameBufferBackend<Color = Rgb565>,
{
    framebuffer: Option<FrameBuf<Rgb565, FB>>,
    signal: &'static EmbassyTransferSignal,
}

impl<FB> EmbassyWaitTransfer<FB>
where
    FB: DMACapableFrameBufferBackend<Color = Rgb565>,
{
    /// Build a transfer token and reset `signal` before starting DMA.
    pub fn new(framebuffer: FrameBuf<Rgb565, FB>, signal: &'static EmbassyTransferSignal) -> Self {
        signal.reset();
        Self {
            framebuffer: Some(framebuffer),
            signal,
        }
    }

    /// Access the `'static` signal handle wired to this transfer.
    pub const fn signal_handle(&self) -> &'static EmbassyTransferSignal {
        self.signal
    }
}

impl<FB> DmaTransfer for EmbassyWaitTransfer<FB>
where
    FB: DMACapableFrameBufferBackend<Color = Rgb565>,
{
    type Buffer = FrameBuf<Rgb565, FB>;

    fn is_done(&self) -> bool {
        self.signal.is_signaled()
    }

    fn wait(self) -> Self::Buffer {
        while !self.is_done() {
            core::hint::spin_loop();
        }
        self.framebuffer
            .expect("EmbassyWaitTransfer consumed after completion")
    }
}

/// Future adapter for [`EmbassyWaitTransfer`].
pub struct EmbassyWaitTransferFuture<FB>
where
    FB: DMACapableFrameBufferBackend<Color = Rgb565>,
{
    xfer: Option<EmbassyWaitTransfer<FB>>,
}

impl<FB> AsyncDmaTransfer for EmbassyWaitTransfer<FB>
where
    FB: DMACapableFrameBufferBackend<Color = Rgb565>,
{
    type WaitFuture = EmbassyWaitTransferFuture<FB>;

    fn wait_async(self) -> Self::WaitFuture {
        EmbassyWaitTransferFuture { xfer: Some(self) }
    }
}

impl<FB: DMACapableFrameBufferBackend<Color = Rgb565>> Unpin for EmbassyWaitTransferFuture<FB> {}

impl<FB> Future for EmbassyWaitTransferFuture<FB>
where
    FB: DMACapableFrameBufferBackend<Color = Rgb565>,
{
    type Output = FrameBuf<Rgb565, FB>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let xfer = this
            .xfer
            .as_mut()
            .expect("EmbassyWaitTransferFuture polled after completion");
        match xfer.signal.slot.poll_wait(cx) {
            Poll::Ready(()) => Poll::Ready(
                this.xfer
                    .take()
                    .expect("EmbassyWaitTransferFuture polled after completion")
                    .framebuffer
                    .expect("EmbassyWaitTransferFuture polled after completion"),
            ),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// Monotonic frame delta helper.
///
/// Uses [`embassy_time::Instant`] on `no_std` firmware and `std::time::Instant` when the
/// crate's `std` feature is enabled (host examples/tests).
pub struct FrameClock {
    #[cfg(feature = "std")]
    last: Option<std::time::Instant>,
    #[cfg(not(feature = "std"))]
    last: Option<Instant>,
}

impl FrameClock {
    pub const fn new() -> Self {
        Self { last: None }
    }

    /// Milliseconds since the previous call (capped at `u32::MAX`).
    pub fn tick_ms(&mut self) -> u32 {
        #[cfg(feature = "std")]
        {
            let now = std::time::Instant::now();
            let dt = match self.last {
                Some(prev) => now.duration_since(prev).as_millis(),
                None => 0,
            };
            self.last = Some(now);
            dt.min(u32::MAX as u128) as u32
        }
        #[cfg(not(feature = "std"))]
        {
            let now = Instant::now();
            let dt = match self.last {
                Some(prev) => (now - prev).as_millis(),
                None => 0,
            };
            self.last = Some(now);
            dt.min(u32::MAX as u64) as u32
        }
    }
}

impl Default for FrameClock {
    fn default() -> Self {
        Self::new()
    }
}

/// Fixed-cadence async frame pacer using `embassy_time`.
///
/// Tracks frame deadlines without drift and exposes [`next_deadline`](Self::next_deadline)
/// so UI tasks can `select` between input events and the next tick/animation frame.
pub struct FramePacer {
    interval: Duration,
    last_tick: Option<Instant>,
    next_deadline: Option<Instant>,
}

impl FramePacer {
    /// Create a pacer with the given frame interval.
    pub const fn new(interval: Duration) -> Self {
        Self {
            interval,
            last_tick: None,
            next_deadline: None,
        }
    }

    /// Create a pacer targeting `fps` frames per second (clamped to `>= 1`).
    pub const fn from_fps(fps: u32) -> Self {
        let clamped = if fps == 0 { 1 } else { fps };
        let ms = (1000 / clamped) as u64;
        Self::new(Duration::from_millis(if ms == 0 { 1 } else { ms }))
    }

    /// Configured frame interval.
    pub const fn interval(&self) -> Duration {
        self.interval
    }

    /// Reset stored timestamps (useful when resuming from an idle sleep state).
    pub fn reset(&mut self) {
        self.last_tick = None;
        self.next_deadline = None;
    }

    /// Next scheduled frame deadline (or `Instant::now() + interval` if uninitialized).
    pub fn next_deadline(&mut self) -> Instant {
        let now = Instant::now();
        *self.next_deadline.get_or_insert(now + self.interval)
    }

    /// Measure elapsed milliseconds since the previous tick without sleeping.
    pub fn tick_ms(&mut self) -> u32 {
        let now = Instant::now();
        let dt = match self.last_tick {
            Some(prev) => now.saturating_duration_since(prev).as_millis(),
            None => 0,
        };
        self.last_tick = Some(now);
        self.next_deadline = Some(now + self.interval);
        dt.min(u32::MAX as u64) as u32
    }

    /// Wait until the next frame deadline (without drifting) and return elapsed `dt_ms`.
    pub async fn wait_next_frame(&mut self) -> u32 {
        let deadline = self.next_deadline();
        let now = Instant::now();
        if deadline > now {
            Timer::at(deadline).await;
        }
        let woke = Instant::now();
        let dt = match self.last_tick {
            Some(prev) => woke.saturating_duration_since(prev).as_millis(),
            None => self.interval.as_millis(),
        };
        self.last_tick = Some(woke);
        let next = deadline + self.interval;
        self.next_deadline = Some(if next > woke {
            next
        } else {
            woke + self.interval
        });
        dt.min(u32::MAX as u64) as u32
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use embedded_graphics_core::pixelcolor::RgbColor;
    use embedded_graphics_framebuf::backends::{EndianCorrectedBuffer, EndianCorrection};

    type TestBackend = EndianCorrectedBuffer<'static, Rgb565>;

    fn make_fb() -> FrameBuf<Rgb565, TestBackend> {
        let data: &'static mut [Rgb565] = std::vec![Rgb565::BLACK; 4].leak();
        FrameBuf::new(
            EndianCorrectedBuffer::new(data, EndianCorrection::ToLittleEndian),
            2,
            2,
        )
    }

    #[test]
    fn embassy_transfer_signal_and_wait_async() {
        static SIG: EmbassyTransferSignal = EmbassyTransferSignal::new();
        let fb = make_fb();
        let xfer = EmbassyWaitTransfer::new(fb, &SIG);
        assert!(!xfer.is_done());

        // Simulate ISR waking via shared `&'static EmbassyTransferSignal`.
        xfer.signal_handle().signal();
        assert!(xfer.is_done());

        let mut fut = xfer.wait_async();
        let waker = core::task::Waker::noop();
        let mut cx = Context::from_waker(waker);
        assert!(matches!(Pin::new(&mut fut).poll(&mut cx), Poll::Ready(_)));
    }
}
