//! Compact 96×64 Embassy integration example using [`MicroGuiContext`],
//! [`Theme::compact`], [`FramePacer`], and [`GuiContext::render_dirty_buffered_async`].
//!
//! Also demonstrates ISR-safe DMA completion via [`EmbassyTransferSignal`] and
//! [`EmbassyWaitTransfer`] for double-buffered swap-chain targets.
//!
//! Run: `cargo run --example embassy_gui_frame --features embassy,std`

use core::future::Future;
use core::pin::pin;
use core::task::{Context, Poll, Waker};

use embedded_graphics_core::pixelcolor::{Rgb565, RgbColor};
use embedded_gui::prelude::*;
use embedded_gui::{
    AsyncDmaTransfer, EmbassyTransferSignal, EmbassyWaitTransfer, EndianCorrectedBuffer,
    EndianCorrection, FrameBuf, FramePacer,
};

struct MockAsyncSpiPanel {
    width: u32,
    height: u32,
    transfers: usize,
    pixels_written: usize,
}

impl MockAsyncSpiPanel {
    const fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            transfers: 0,
            pixels_written: 0,
        }
    }
}

impl AsyncFlushTarget for MockAsyncSpiPanel {
    type Error = ();

    async fn flush_region(&mut self, rect: Rect, pixels: &[Rgb565]) -> Result<(), Self::Error> {
        debug_assert!(rect.right() <= self.width as i32);
        debug_assert!(rect.bottom() <= self.height as i32);
        self.transfers += 1;
        self.pixels_written += pixels.len();
        Ok(())
    }
}

async fn run_embassy_ui_tick(
    gui: &mut MicroGuiContext<'_>,
    panel: &mut MockAsyncSpiPanel,
    scratch: &mut [Rgb565],
    pacer: &mut FramePacer,
) {
    let dt_ms = pacer.tick_ms().max(16);
    let _ = gui.tick_input(dt_ms);

    if gui.has_dirty() {
        let _ = gui.render_dirty_buffered_async(panel, scratch).await;
        gui.clear_dirty();
    }
}

fn main() {
    // 1. Minimal SRAM UI context (8 nodes, 4 events, 4 dirty rects) for a 96x64 panel.
    let mut gui = MicroGuiContext::new(Rect::new(0, 0, 96, 64));
    gui.set_theme(Theme::compact()).unwrap();

    let header = gui
        .add_themed_label(Rect::new(2, 2, 92, 8), "SSD1357 96x64")
        .unwrap();
    let progress = gui
        .add_themed_progress_bar(Rect::new(2, 14, 92, 8), 0.72)
        .unwrap();
    let _next_btn = gui
        .add_themed_button(Rect::new(2, 28, 92, 14), "NEXT (TAP)")
        .unwrap();
    let _ = (header, progress);

    // 2. Small 96x8 scratch buffer (1.5 KiB) streams dirty bands over async SPI.
    let mut scratch = [Rgb565::BLACK; 96 * 8];
    let mut panel = MockAsyncSpiPanel::new(96, 64);
    let mut pacer = FramePacer::from_fps(30);

    {
        let fut = pin!(run_embassy_ui_tick(
            &mut gui,
            &mut panel,
            &mut scratch,
            &mut pacer
        ));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(matches!(fut.poll(&mut cx), Poll::Ready(())));
    }

    // 3. Demonstrate ISR-safe EmbassyTransferSignal + EmbassyWaitTransfer.
    static DMA_DONE: EmbassyTransferSignal = EmbassyTransferSignal::new();
    let mut fb_mem = [Rgb565::BLACK; 16];
    let fb = FrameBuf::new(
        EndianCorrectedBuffer::new(&mut fb_mem, EndianCorrection::ToLittleEndian),
        4,
        4,
    );
    let xfer = EmbassyWaitTransfer::new(fb, &DMA_DONE);
    DMA_DONE.signal();
    let mut wait_fut = pin!(xfer.wait_async());
    let mut cx = Context::from_waker(Waker::noop());
    assert!(matches!(wait_fut.as_mut().poll(&mut cx), Poll::Ready(_)));

    println!(
        "Embassy 96x64 async flush ok: {} SPI region transfers, {} pixels",
        panel.transfers, panel.pixels_written
    );
}
