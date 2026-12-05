use crate::{
    geometry::Rect,
    render::RenderCtx,
    style::{VisualState, lerp_style},
    widget::WidgetId,
};
use embedded_graphics_core::pixelcolor::Rgb565;

use super::*;

/// Trait for asynchronous display targets that flush rendered RGB565 rectangular slices
/// (for example over Embassy `embedded-hal-async` SPI/I2C).
#[allow(async_fn_in_trait)]
pub trait AsyncFlushTarget {
    type Error;

    /// Flush `pixels` (row-major, length `rect.w * rect.h`) to the panel at `rect`.
    async fn flush_region(&mut self, rect: Rect, pixels: &[Rgb565]) -> Result<(), Self::Error>;
}

impl<'a, const NODES: usize, const EVENTS: usize, const DIRTY: usize>
    GuiContext<'a, NODES, EVENTS, DIRTY>
{
    pub fn render<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
    {
        let mut ctx = RenderCtx::new(target, self.viewport);
        ctx.set_quality(self.render_quality);
        self.render_into(&mut ctx, 0, 0, 255)
    }

    /// Like [`GuiContext::render`], but every widget's translucency is composited
    /// with true per-pixel alpha blending instead of ordered dithering. Requires
    /// a readback-capable target ([`PixelRead`](crate::PixelRead)), e.g. a
    /// [`Framebuffer`](crate::Framebuffer) used as a software back buffer.
    pub fn render_composited<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>
            + crate::render::PixelRead,
    {
        let mut ctx = RenderCtx::compositing(target, self.viewport);
        ctx.set_quality(self.render_quality);
        self.render_into::<D, crate::render::Blend>(&mut ctx, 0, 0, 255)
    }

    pub fn render_dirty<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
    {
        let slice = self.dirty.as_slice();
        if slice.is_empty() {
            return Ok(());
        }

        if slice.len() == 1 {
            let mut ctx = RenderCtx::with_dirty(target, self.viewport, slice[0]);
            ctx.set_quality(self.render_quality);
            return self.render_into(&mut ctx, 0, 0, 255);
        }

        if let Some(bound) = self.dirty.bounding_rect() {
            let area_bound = bound.w as u64 * bound.h as u64;
            let sum_area: u64 = slice.iter().map(|r| r.w as u64 * r.h as u64).sum();
            // If bounding rect area is close to sum of individual areas (overlap or cluster),
            // render bounding rect in 1 pass to avoid multiple tree sweeps
            if area_bound <= sum_area + (sum_area / 2) {
                let mut ctx = RenderCtx::with_dirty(target, self.viewport, bound);
                ctx.set_quality(self.render_quality);
                return self.render_into(&mut ctx, 0, 0, 255);
            }
        }

        for dirty in slice {
            let mut ctx = RenderCtx::with_dirty(target, self.viewport, *dirty);
            ctx.set_quality(self.render_quality);
            self.render_into(&mut ctx, 0, 0, 255)?;
        }
        Ok(())
    }

    /// Renders dirty regions to a hardware display controller implementing [`crate::render::WindowedDrawTarget`].
    /// Sets the physical controller's column/row window bounds (`set_window`) before rendering,
    /// enabling hardware SPI/DMA transfers exclusively to the dirty sub-window.
    pub fn render_dirty_windowed<D>(&self, target: &mut D) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>
            + crate::render::WindowedDrawTarget,
    {
        let slice = self.dirty.as_slice();
        if slice.is_empty() {
            return Ok(());
        }

        for dirty in slice {
            let eg_rect = embedded_graphics_core::primitives::Rectangle::new(
                embedded_graphics_core::geometry::Point::new(dirty.x, dirty.y),
                embedded_graphics_core::geometry::Size::new(dirty.w, dirty.h),
            );
            target.set_window(&eg_rect)?;
            let mut ctx = RenderCtx::with_dirty(target, self.viewport, *dirty);
            ctx.set_quality(self.render_quality);
            self.render_into(&mut ctx, 0, 0, 255)?;
        }
        Ok(())
    }

    /// Renders one sub-rectangle into `scratch_buffer` (which must hold at least
    /// `rect.w * rect.h` pixels) and returns the active slice length.
    fn render_rect_to_scratch(&self, rect: Rect, scratch_buffer: &mut [Rgb565]) -> usize {
        let total_pixels = (rect.w as usize).saturating_mul(rect.h as usize);
        let mut fb = crate::framebuffer::FramebufferSlice::new(scratch_buffer, rect.w, rect.h);
        let bg = self.theme.panel.background.unwrap_or(Rgb565::new(0, 0, 0));
        fb.clear_color(bg);
        let mut ctx = RenderCtx::new(&mut fb, Rect::new(0, 0, rect.w, rect.h));
        ctx.set_quality(self.render_quality);
        let _ = self.render_into(&mut ctx, -rect.x, -rect.y, 255);
        total_pixels
    }

    /// Renders dirty regions into a small caller-provided scratch pixel buffer, then
    /// contiguously flushes each region to the display target.
    ///
    /// This eliminates visual flicker and dramatically speeds up partial updates on
    /// SPI/I2C displays without requiring a full RAM framebuffer.
    pub fn render_dirty_buffered<D>(
        &self,
        target: &mut D,
        scratch_buffer: &mut [Rgb565],
    ) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
    {
        self.render_dirty_buffered_with(scratch_buffer, |chunk_rect, pixels| {
            let area = embedded_graphics_core::primitives::Rectangle::new(
                embedded_graphics_core::geometry::Point::new(chunk_rect.x, chunk_rect.y),
                embedded_graphics_core::geometry::Size::new(chunk_rect.w, chunk_rect.h),
            );
            target.fill_contiguous(&area, pixels.iter().copied())
        })
    }

    /// Like [`GuiContext::render_dirty_buffered`], but sets the physical display window
    /// on a [`WindowedDrawTarget`](crate::render::WindowedDrawTarget) before flushing each
    /// rendered region or scanline band.
    pub fn render_dirty_buffered_windowed<D>(
        &self,
        target: &mut D,
        scratch_buffer: &mut [Rgb565],
    ) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>
            + crate::render::WindowedDrawTarget,
    {
        self.render_dirty_buffered_with(scratch_buffer, |chunk_rect, pixels| {
            let area = embedded_graphics_core::primitives::Rectangle::new(
                embedded_graphics_core::geometry::Point::new(chunk_rect.x, chunk_rect.y),
                embedded_graphics_core::geometry::Size::new(chunk_rect.w, chunk_rect.h),
            );
            target.set_window(&area)?;
            target.fill_contiguous(&area, pixels.iter().copied())
        })
    }

    /// Renders dirty regions into a caller-provided scratch buffer and invokes `flush`
    /// for each rendered rectangle or scanline band.
    pub fn render_dirty_buffered_with<F, E>(
        &self,
        scratch_buffer: &mut [Rgb565],
        mut flush: F,
    ) -> Result<(), E>
    where
        F: FnMut(Rect, &[Rgb565]) -> Result<(), E>,
    {
        let mut chunks = DirtyChunkIter::new(self.dirty.as_slice(), scratch_buffer.len());
        while let Some(chunk) = chunks.next() {
            let len = self.render_rect_to_scratch(chunk, scratch_buffer);
            flush(chunk, &scratch_buffer[..len])?;
        }
        Ok(())
    }

    /// Asynchronous variant of [`GuiContext::render_dirty_buffered`] for [`AsyncFlushTarget`]
    /// displays (such as Embassy `embedded-hal-async` SPI/I2C drivers).
    ///
    /// Renders each dirty region (or scanline band if `scratch_buffer` is smaller than the
    /// dirty region) into `scratch_buffer` and awaits `target.flush_region(rect, pixels)`
    /// without allocating a full-frame buffer.
    pub async fn render_dirty_buffered_async<D>(
        &self,
        target: &mut D,
        scratch_buffer: &mut [Rgb565],
    ) -> Result<(), D::Error>
    where
        D: AsyncFlushTarget + ?Sized,
    {
        let mut chunks = DirtyChunkIter::new(self.dirty.as_slice(), scratch_buffer.len());
        while let Some(chunk) = chunks.next() {
            let len = self.render_rect_to_scratch(chunk, scratch_buffer);
            target.flush_region(chunk, &scratch_buffer[..len]).await?;
        }
        Ok(())
    }

    /// Closure-based asynchronous variant of [`GuiContext::render_dirty_buffered`].
    ///
    /// Accepts an `async |rect, pixels| ...` closure that receives each rendered dirty
    /// chunk and streams it to the display panel.
    pub async fn render_dirty_buffered_async_with<F, E>(
        &self,
        scratch_buffer: &mut [Rgb565],
        mut flush: F,
    ) -> Result<(), E>
    where
        F: AsyncFnMut(Rect, &[Rgb565]) -> Result<(), E>,
    {
        let mut chunks = DirtyChunkIter::new(self.dirty.as_slice(), scratch_buffer.len());
        while let Some(chunk) = chunks.next() {
            let len = self.render_rect_to_scratch(chunk, scratch_buffer);
            flush(chunk, &scratch_buffer[..len]).await?;
        }
        Ok(())
    }

    /// Renders only the dirty regions, using occlusion-aware damage tracking
    /// (after <https://bensimms.moe/reverse-engineering-scooter/>, footnote
    /// 7) instead of a flat dirty-rect list: a widget subtree that neither
    /// intersects the accumulated dirty regions nor anything already
    /// guaranteed to be freshly repainted is skipped entirely without being
    /// visited, and a container whose children fully, opaquely cover its
    /// dirty area is skipped from repainting its own background — see
    /// [`crate::damage::DamageTree`] for the exact rules.
    ///
    /// Falls back to [`Self::render_dirty`] (always correct, no occlusion
    /// pruning) if the internal quadtree's fixed capacity is exhausted by a
    /// pathological number of simultaneously-disjoint dirty regions in a
    /// single frame, rather than risk silently dropping one.
    pub fn render_dirty_occlusion<D>(&mut self, target: &mut D) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
    {
        const DEPTH: u8 = 3;
        const Q_NODES: usize = crate::quadtree::node_count_for_depth(DEPTH);
        const PER_NODE: usize = 4;

        let slice = self.dirty.as_slice();
        if slice.is_empty() {
            return Ok(());
        }

        let mut damage: crate::damage::DamageTree<Q_NODES, PER_NODE> =
            crate::damage::DamageTree::new(self.viewport, DEPTH);
        for &rect in slice {
            if damage.mark_dirty(rect).is_err() {
                return self.render_dirty(target);
            }
        }

        let mut ctx = RenderCtx::new(target, self.viewport);
        ctx.set_quality(self.render_quality);

        let root_ids: heapless::Vec<WidgetId, NODES> = self
            .widgets
            .iter()
            .filter(|node| node.parent.is_none())
            .map(|node| node.id)
            .collect();
        for root in root_ids {
            self.walk_occlusion(&mut ctx, &mut damage, root)?;
        }
        Ok(())
    }

    /// Post-order occlusion walk for one widget subtree: recurses into
    /// children first, then repaints `id` itself only if damage remains
    /// after accounting for whatever its children just covered. Returns
    /// whether anything in this subtree was repainted (currently unused by
    /// the caller, but useful for instrumentation/testing).
    fn walk_occlusion<D>(
        &self,
        ctx: &mut RenderCtx<'_, D, crate::render::Dither>,
        damage: &mut crate::damage::DamageTree<{ crate::quadtree::node_count_for_depth(3) }, 4>,
        id: WidgetId,
    ) -> Result<bool, D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
    {
        let Some(bounds) = self.absolute_rect(id) else {
            return Ok(false);
        };
        if bounds.is_empty() || !damage.overlaps_before(bounds) {
            return Ok(false);
        }

        let child_ids: heapless::Vec<WidgetId, NODES> = self
            .widgets
            .iter()
            .filter(|node| node.parent == Some(id))
            .map(|node| node.id)
            .collect();
        let mut child_painted = false;
        for child in child_ids {
            child_painted |= self.walk_occlusion(ctx, damage, child)?;
        }

        if !damage.overlaps_after(bounds) {
            return Ok(child_painted);
        }

        if let Some(is_opaque) = self.paint_single_node(ctx, id, bounds)? {
            if is_opaque {
                let _ = damage.mark_overdrawn(bounds);
            }
            return Ok(true);
        }
        Ok(child_painted)
    }

    /// Paints one node in isolation (visibility/clip-checked, style-resolved
    /// exactly like [`Self::render_into`]'s per-node body), returning
    /// `Some(is_opaque_cover)` if it was actually painted — `is_opaque_cover`
    /// is true when the resolved style fully, opaquely fills `bounds` (solid
    /// background, full opacity, square corners), the precondition for
    /// marking it overdrawn.
    fn paint_single_node<D>(
        &self,
        ctx: &mut RenderCtx<'_, D, crate::render::Dither>,
        id: WidgetId,
        bounds: Rect,
    ) -> Result<Option<bool>, D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
    {
        if !self.effective_visible(id) {
            return Ok(None);
        }
        let Some(node) = self.node(id) else {
            return Ok(None);
        };

        let base_clip = self.inherited_clip(id).unwrap_or(self.viewport);
        if bounds.intersection(base_clip).is_empty() {
            return Ok(None);
        }
        let old_clip = ctx.clip();
        ctx.set_clip(old_clip.intersection(base_clip));

        let state = if self.pressed.is_some_and(|pressed| pressed.id == id) {
            VisualState::Pressed
        } else if Some(id) == self.focus {
            VisualState::Focused
        } else if !self.effective_enabled(id) {
            VisualState::Disabled
        } else {
            VisualState::Normal
        };

        let mut render_node = *node;
        let class_style = node.style_class.and_then(|class| {
            self.class_styles
                .iter()
                .find(|(class_id, _)| *class_id == class)
                .map(|(_, style)| *style)
        });
        let resolve_state_style = |vs: VisualState| {
            class_style
                .map(|style| style.resolve(vs))
                .unwrap_or_else(|| render_node.style.resolve(vs))
        };
        let active_style = if let Some((from, to, t)) = self.state_transition_progress(id) {
            lerp_style(resolve_state_style(from), resolve_state_style(to), t)
        } else {
            resolve_state_style(state)
        };
        render_node.style = render_node.style.with_state_override(state, active_style);

        render_node.render_at(ctx, bounds, state)?;
        ctx.set_clip(old_clip);

        let is_opaque_cover = active_style.background.is_some()
            && active_style.opacity == 255
            && active_style.corner_radius == 0;
        Ok(Some(is_opaque_cover))
    }

    pub fn render_with_offset<D>(
        &self,
        target: &mut D,
        offset_x: i32,
        offset_y: i32,
    ) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
    {
        self.render_with_offset_and_opacity(target, offset_x, offset_y, 255)
    }

    pub fn render_with_offset_and_opacity<D>(
        &self,
        target: &mut D,
        offset_x: i32,
        offset_y: i32,
        opacity: u8,
    ) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
    {
        let mut ctx = RenderCtx::new(target, self.viewport);
        ctx.set_quality(self.render_quality);
        self.render_into(&mut ctx, offset_x, offset_y, opacity)
    }

    pub fn render_with_offset_opacity_and_clip<D>(
        &self,
        target: &mut D,
        offset_x: i32,
        offset_y: i32,
        opacity: u8,
        clip: Rect,
    ) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
    {
        let mut ctx = RenderCtx::new(target, self.viewport);
        ctx.set_quality(self.render_quality);
        let old_clip = ctx.clip();
        ctx.set_clip(old_clip.intersection(clip));
        self.render_into(&mut ctx, offset_x, offset_y, opacity)
    }

    pub(crate) fn render_into<D, C>(
        &self,
        ctx: &mut RenderCtx<'_, D, C>,
        offset_x: i32,
        offset_y: i32,
        opacity: u8,
    ) -> Result<(), D::Error>
    where
        D: embedded_graphics_core::draw_target::DrawTarget<Color = Rgb565>,
        C: crate::render::Compositor<D>,
    {
        for node in &self.widgets {
            if !self.effective_visible(node.id) {
                continue;
            }
            let Some(base_rect) = self.absolute_rect(node.id) else {
                continue;
            };
            let rect = Rect::new(
                base_rect.x + offset_x,
                base_rect.y + offset_y,
                base_rect.w,
                base_rect.h,
            );
            let base_clip = self.inherited_clip(node.id).unwrap_or(self.viewport);
            let clip = Rect::new(
                base_clip.x + offset_x,
                base_clip.y + offset_y,
                base_clip.w,
                base_clip.h,
            );
            if rect.intersection(clip).is_empty() {
                continue;
            }
            let old_clip = ctx.clip();
            ctx.set_clip(old_clip.intersection(clip));
            let state = if self.pressed.is_some_and(|pressed| pressed.id == node.id) {
                VisualState::Pressed
            } else if Some(node.id) == self.focus {
                VisualState::Focused
            } else if !self.effective_enabled(node.id) {
                VisualState::Disabled
            } else {
                VisualState::Normal
            };
            let mut render_node = *node;
            let class_style = node.style_class.and_then(|class| {
                self.class_styles
                    .iter()
                    .find(|(id, _)| *id == class)
                    .map(|(_, style)| *style)
            });
            let resolve_state_style = |vs: VisualState| {
                class_style
                    .map(|style| style.resolve(vs))
                    .unwrap_or_else(|| render_node.style.resolve(vs))
            };
            let active_style = if let Some((from, to, t)) = self.state_transition_progress(node.id)
            {
                lerp_style(resolve_state_style(from), resolve_state_style(to), t)
            } else {
                resolve_state_style(state)
            };
            render_node.style = render_node.style.with_state_override(state, active_style);
            if opacity < 255 {
                let apply = |v: u8| -> u8 { ((v as u16 * opacity as u16) / 255) as u8 };
                render_node.style.normal.opacity = apply(render_node.style.normal.opacity);
                render_node.style.focused.opacity = apply(render_node.style.focused.opacity);
                render_node.style.pressed.opacity = apply(render_node.style.pressed.opacity);
                render_node.style.disabled.opacity = apply(render_node.style.disabled.opacity);
            }
            render_node.render_at(ctx, rect, state)?;
            ctx.set_clip(old_clip);
        }
        Ok(())
    }
}

/// Iterates over dirty rectangles subdivided to fit a caller-provided scratch buffer.
struct DirtyChunkIter<'a> {
    rects: &'a [Rect],
    scratch_len: usize,
    idx: usize,
    x: i32,
    y: i32,
    active: bool,
}

impl<'a> DirtyChunkIter<'a> {
    fn new(rects: &'a [Rect], scratch_len: usize) -> Self {
        Self {
            rects,
            scratch_len,
            idx: 0,
            x: 0,
            y: 0,
            active: false,
        }
    }

    fn next(&mut self) -> Option<Rect> {
        if self.scratch_len == 0 {
            return None;
        }
        while self.idx < self.rects.len() {
            let dirty = self.rects[self.idx];
            if dirty.is_empty() {
                self.idx += 1;
                self.active = false;
                continue;
            }
            let total_pixels = (dirty.w as usize).saturating_mul(dirty.h as usize);
            if total_pixels <= self.scratch_len {
                self.idx += 1;
                self.active = false;
                return Some(dirty);
            }
            if !self.active {
                self.x = dirty.x;
                self.y = dirty.y;
                self.active = true;
            }
            if self.scratch_len >= dirty.w as usize {
                let band_height = (self.scratch_len / dirty.w as usize) as u32;
                let h = band_height.min((dirty.bottom() - self.y) as u32);
                let chunk = Rect::new(dirty.x, self.y, dirty.w, h);
                self.y += h as i32;
                if self.y >= dirty.bottom() {
                    self.idx += 1;
                    self.active = false;
                }
                return Some(chunk);
            }
            let chunk_w = self.scratch_len as u32;
            let w = chunk_w.min((dirty.right() - self.x) as u32);
            let chunk = Rect::new(self.x, self.y, w, 1);
            self.x += w as i32;
            if self.x >= dirty.right() {
                self.x = dirty.x;
                self.y += 1;
                if self.y >= dirty.bottom() {
                    self.idx += 1;
                    self.active = false;
                }
            }
            return Some(chunk);
        }
        None
    }
}
