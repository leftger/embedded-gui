pub mod builders;
pub mod core_impl;
pub mod input;
pub mod mutators;
pub mod present;
pub mod render;
pub mod types;

pub use builders::WidgetBuilder;
#[allow(unused_imports)]
pub(crate) use input::*;
pub use render::AsyncFlushTarget;
pub use types::*;

#[cfg(test)]
mod tests {
    use crate::GuiContext;
    use crate::geometry::Rect;
    use crate::input::{InputEvent, PointerButton, UiEvent};

    #[test]
    fn test_context_initialization() {
        let viewport = Rect::new(0, 0, 320, 240);
        let ctx: GuiContext<32, 16, 16> = GuiContext::new(viewport);
        assert_eq!(ctx.viewport(), viewport);
        assert_eq!(ctx.widgets().len(), 0);
        assert_eq!(ctx.focus(), None);
    }

    #[test]
    fn test_widget_addition_and_focus() {
        let viewport = Rect::new(0, 0, 320, 240);
        let mut ctx: GuiContext<32, 16, 16> = GuiContext::new(viewport);

        let btn1 = ctx
            .add_themed_button(Rect::new(10, 10, 80, 30), "Button 1")
            .unwrap();
        let btn2 = ctx
            .add_themed_button(Rect::new(10, 50, 80, 30), "Button 2")
            .unwrap();

        assert_eq!(ctx.widgets().len(), 2);
        // Automatically focuses first focusable widget
        assert_eq!(ctx.focus(), Some(btn1));

        ctx.set_focus(Some(btn2)).unwrap();
        assert_eq!(ctx.focus(), Some(btn2));
    }

    #[test]
    fn test_state_mutations() {
        let viewport = Rect::new(0, 0, 320, 240);
        let mut ctx: GuiContext<32, 16, 16> = GuiContext::new(viewport);

        let progress_id = ctx
            .add_themed_progress_bar(Rect::new(10, 10, 100, 10), 0.5)
            .unwrap();
        ctx.set_progress(progress_id, 0.75).unwrap();

        let toggle_id = ctx
            .add_themed_toggle(Rect::new(10, 30, 40, 20), "Toggle", false)
            .unwrap();
        ctx.set_toggle(toggle_id, true).unwrap();

        ctx.set_enabled(progress_id, false).unwrap();
        assert!(!ctx.effective_enabled(progress_id));
    }

    #[test]
    fn test_input_handling() {
        let viewport = Rect::new(0, 0, 320, 240);
        let mut ctx: GuiContext<32, 16, 16> = GuiContext::new(viewport);

        let btn = ctx
            .add_themed_button(Rect::new(10, 10, 80, 30), "Press")
            .unwrap();

        // Pointer down inside button
        ctx.handle_input(InputEvent::Pointer {
            x: 15,
            y: 15,
            state: crate::input::PointerState::Pressed,
            button: PointerButton::Primary,
        })
        .unwrap();

        // Pointer up emits click event
        ctx.handle_input(InputEvent::Pointer {
            x: 15,
            y: 15,
            state: crate::input::PointerState::Released,
            button: PointerButton::Primary,
        })
        .unwrap();

        let events = &ctx.events;
        assert!(
            events
                .iter()
                .any(|e| matches!(e, UiEvent::Clicked(id) if id == &btn))
        );
    }

    #[test]
    fn test_render_dirty_buffered() {
        use embedded_graphics_core::pixelcolor::{Rgb565, RgbColor};
        let viewport = Rect::new(0, 0, 320, 240);
        let mut ctx: GuiContext<32, 16, 16> = GuiContext::new(viewport);
        let btn = ctx
            .add_themed_button(Rect::new(10, 10, 80, 30), "Buffered")
            .unwrap();

        let mut display = crate::test_buffer::TestBuffer::new(320, 240);
        let mut scratch = [Rgb565::BLACK; 256];

        // Mark button dirty
        ctx.dirty.add(Rect::new(10, 10, 80, 30)).unwrap();
        ctx.render_dirty_buffered(&mut display, &mut scratch)
            .unwrap();

        assert!(ctx.node(btn).is_some());
    }

    #[test]
    fn test_spatial_focus_navigation_2d() {
        use crate::input::NavDirection;
        let viewport = Rect::new(0, 0, 320, 240);
        let mut ctx: GuiContext<32, 16, 16> = GuiContext::new(viewport);

        // 2x2 grid:
        // [btn_tl (0,0)]    [btn_tr (100,0)]
        // [btn_bl (0,50)]   [btn_br (100,50)]
        let btn_tl = ctx
            .add_themed_button(Rect::new(0, 0, 50, 30), "TL")
            .unwrap();
        let btn_tr = ctx
            .add_themed_button(Rect::new(100, 0, 50, 30), "TR")
            .unwrap();
        let btn_bl = ctx
            .add_themed_button(Rect::new(0, 50, 50, 30), "BL")
            .unwrap();
        let btn_br = ctx
            .add_themed_button(Rect::new(100, 50, 50, 30), "BR")
            .unwrap();

        assert_eq!(ctx.focus(), Some(btn_tl));

        // Moving Down should go to btn_bl, NOT btn_tr!
        ctx.handle_input(InputEvent::Down).unwrap();
        assert_eq!(ctx.focus(), Some(btn_bl));

        // Moving Right should go to btn_br
        ctx.handle_input(InputEvent::Right).unwrap();
        assert_eq!(ctx.focus(), Some(btn_br));

        // Moving Up should go to btn_tr
        ctx.handle_input(InputEvent::Up).unwrap();
        assert_eq!(ctx.focus(), Some(btn_tr));

        // Moving Left should go back to btn_tl
        ctx.handle_input(InputEvent::Left).unwrap();
        assert_eq!(ctx.focus(), Some(btn_tl));

        // Explicit method call works too:
        assert!(ctx.move_focus_direction(NavDirection::Down).unwrap());
        assert_eq!(ctx.focus(), Some(btn_bl));
    }

    #[test]
    fn test_render_dirty_buffered_async_and_windowed_compact_96x64() {
        use core::pin::pin;
        use core::task::{Context, Poll, Waker};
        use embedded_graphics_core::draw_target::DrawTarget;
        use embedded_graphics_core::geometry::{OriginDimensions, Size};
        use embedded_graphics_core::pixelcolor::{Rgb565, RgbColor};
        use embedded_graphics_core::primitives::Rectangle;

        struct MockWindowedPanel {
            pixels: [Rgb565; 96 * 64],
            windows: usize,
        }
        impl OriginDimensions for MockWindowedPanel {
            fn size(&self) -> Size {
                Size::new(96, 64)
            }
        }
        impl DrawTarget for MockWindowedPanel {
            type Color = Rgb565;
            type Error = core::convert::Infallible;
            fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Self::Error>
            where
                I: IntoIterator<Item = embedded_graphics_core::Pixel<Self::Color>>,
            {
                for embedded_graphics_core::Pixel(pt, c) in pixels {
                    if pt.x >= 0 && pt.y >= 0 && pt.x < 96 && pt.y < 64 {
                        self.pixels[(pt.y * 96 + pt.x) as usize] = c;
                    }
                }
                Ok(())
            }
        }
        impl crate::render::WindowedDrawTarget for MockWindowedPanel {
            fn set_window(&mut self, _rect: &Rectangle) -> Result<(), Self::Error> {
                self.windows += 1;
                Ok(())
            }
        }

        let mut gui = crate::MicroGuiContext::new(Rect::new(0, 0, 96, 64));
        gui.set_theme(crate::style::Theme::compact()).unwrap();
        gui.add_themed_label(Rect::new(2, 2, 92, 8), "96x64 OK")
            .unwrap();
        gui.add_themed_button(Rect::new(2, 14, 92, 12), "NEXT")
            .unwrap();

        let mut panel = MockWindowedPanel {
            pixels: [Rgb565::BLACK; 96 * 64],
            windows: 0,
        };
        let mut scratch = [Rgb565::BLACK; 96 * 8];
        gui.render_dirty_buffered_windowed(&mut panel, &mut scratch)
            .unwrap();
        assert!(panel.windows > 0);
        assert!(panel.pixels.iter().any(|&p| p != Rgb565::BLACK));

        // Now verify async banded flush on a smaller 48-pixel scratch buffer.
        let mut small_scratch = [Rgb565::BLACK; 48];
        let mut chunks_flushed = 0usize;
        {
            let fut = pin!(gui.render_dirty_buffered_async_with(
                &mut small_scratch,
                async |rect, pixels| {
                    chunks_flushed += 1;
                    assert_eq!(pixels.len(), (rect.w * rect.h) as usize);
                    Ok::<(), ()>(())
                }
            ));
            let mut cx = Context::from_waker(Waker::noop());
            assert_eq!(fut.poll(&mut cx), Poll::Ready(Ok(())));
        }
        assert!(chunks_flushed > 1);

        // And verify AsyncFlushTarget trait path.
        struct AsyncMockPanel {
            flushes: usize,
        }
        impl crate::AsyncFlushTarget for AsyncMockPanel {
            type Error = core::convert::Infallible;
            async fn flush_region(
                &mut self,
                rect: Rect,
                pixels: &[Rgb565],
            ) -> Result<(), Self::Error> {
                assert_eq!(pixels.len(), (rect.w * rect.h) as usize);
                self.flushes += 1;
                Ok(())
            }
        }
        let mut async_panel = AsyncMockPanel { flushes: 0 };
        {
            let fut = pin!(gui.render_dirty_buffered_async(&mut async_panel, &mut small_scratch));
            let mut cx = Context::from_waker(Waker::noop());
            assert_eq!(fut.poll(&mut cx), Poll::Ready(Ok(())));
        }
        assert_eq!(async_panel.flushes, chunks_flushed);
    }
}
