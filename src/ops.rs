//! Collected drawing operations.
//!
//! A [`DrawingContext`](crate::DrawingContext) records into an [`OpTree`] while
//! the user's draw closure runs, and `replay` forwards those commands into a
//! `waterui_graphics::canvas` context (`Cx` for live mounted views or
//! `DrawingCx` for offscreen static recordings).

use alloc::{sync::Arc, vec::Vec};
use std::collections::HashMap;

use kurbo::{Affine, BezPath, PathEl};
use nami::{Computed, Signal as _};
use parley::FontData;
use waterui_core::layout::Point;
#[cfg(feature = "image")]
use waterui_core::layout::{Rect, Size};
#[cfg(feature = "image")]
use waterui_graphics::canvas::Sampling;
use waterui_graphics::canvas::{
    self, Cx, DrawingCx, Font, Glyph, GlyphRun, GlyphStyle, Layer, Paint, StrokeStyle,
};
use waterui_layout::Affine2;

use crate::FillRule;
#[cfg(feature = "image")]
use crate::image::CanvasImage;

/// One collected drawing operation.
#[derive(Debug)]
pub enum Op {
    /// Fill `path` (already recorded in local space) with `paint`.
    Fill {
        /// Geometry transform applied to the whole op.
        transform: Affine,
        /// The path to fill.
        path: BezPath,
        /// Fill rule applied to `path`.
        rule: FillRule,
        /// The paint.
        paint: Computed<Paint>,
    },
    /// Stroke `path` with `stroke` and `paint`.
    Stroke {
        /// Geometry transform applied to the whole op.
        transform: Affine,
        /// The path to stroke.
        path: BezPath,
        /// Stroke style.
        stroke: StrokeStyle,
        /// The paint.
        paint: Computed<Paint>,
    },
    /// Draw one glyph run.
    Glyphs {
        /// Geometry transform applied to the whole op.
        transform: Affine,
        /// The font data backing the run.
        font: FontData,
        /// Font size in points.
        size: f32,
        /// Variation coordinates (`F2Dot14` fixed-point values from `parley`).
        coords: Arc<[i16]>,
        /// Positioned glyphs in the run's local space.
        glyphs: Arc<[Glyph]>,
        /// Fill or stroke style of the run.
        style: GlyphStyle,
        /// The paint.
        paint: Computed<Paint>,
        /// Extra alpha folded over the run (brush alpha).
        alpha: f32,
    },
    /// Draw an image's natural bounds under `transform`.
    #[cfg(feature = "image")]
    Image {
        /// Geometry transform applied to the whole op.
        transform: Affine,
        /// The source image.
        image: CanvasImage,
        /// Destination rectangle in local space.
        dst: Rect,
        /// Sampling mode.
        sampling: Sampling,
    },
    /// Clip `body` to `path`, transformed by `transform`.
    Clip {
        /// Geometry transform applied to the clip shape only.
        transform: Affine,
        /// The clip path in local space.
        path: BezPath,
        /// Fill rule applied to the clip path.
        rule: FillRule,
        /// Ops inside the clip.
        body: Vec<Self>,
    },
    /// Clip `body` to `path`, then isolate it as `layer`.
    Layer {
        /// Geometry transform applied to the clip shape only.
        transform: Affine,
        /// The clip path in local space.
        path: BezPath,
        /// Fill rule applied to the clip path.
        rule: FillRule,
        /// The isolated layer style.
        layer: Layer,
        /// Ops inside the layer.
        body: Vec<Self>,
    },
}

/// A stack of nested scopes; the ops of the innermost open scope are appended
/// to its `ops`.
#[derive(Debug, Default)]
pub struct OpTree {
    frames: Vec<Frame>,
}

#[derive(Debug, Default)]
struct Frame {
    ops: Vec<Op>,
    clip: Option<ClipScope>,
}

#[derive(Debug)]
struct ClipScope {
    transform: Affine,
    path: BezPath,
    rule: FillRule,
    /// Set when the scope is also an isolated layer (`push_alpha_*`,
    /// `push_global_alpha_layer_if_needed`).
    layer: Option<Layer>,
}

impl OpTree {
    /// Pushes an op into the innermost open scope.
    pub fn push(&mut self, op: Op) {
        self.frames
            .last_mut()
            .expect("op pushed with no open frame")
            .ops
            .push(op);
    }

    /// Opens a clip scope.
    pub fn begin_clip(&mut self, transform: Affine, path: BezPath, rule: FillRule) {
        self.frames.push(Frame {
            clip: Some(ClipScope {
                transform,
                path,
                rule,
                layer: None,
            }),
            ..Frame::default()
        });
    }

    /// Opens an isolated layer: clip to `path`, then group `body` as `layer`.
    pub fn begin_layer(&mut self, transform: Affine, path: BezPath, rule: FillRule, layer: Layer) {
        self.frames.push(Frame {
            clip: Some(ClipScope {
                transform,
                path,
                rule,
                layer: Some(layer),
            }),
            ..Frame::default()
        });
    }

    /// Closes the innermost open scope, folding it back into its parent.
    pub fn end(&mut self) {
        let frame = self.frames.pop().expect("pop_layer with no open scope");
        let Some(clip) = frame.clip else {
            unreachable!("scope opened without a clip");
        };
        let op = match clip.layer {
            Some(layer) => Op::Layer {
                transform: clip.transform,
                path: clip.path,
                rule: clip.rule,
                layer,
                body: frame.ops,
            },
            None => Op::Clip {
                transform: clip.transform,
                path: clip.path,
                rule: clip.rule,
                body: frame.ops,
            },
        };
        self.push(op);
    }

    /// Takes the collected ops, leaving the tree ready for the next frame.
    pub fn take(&mut self) -> Vec<Op> {
        debug_assert!(self.frames.len() <= 1, "unbalanced save/restore");
        let frame = self.frames.pop().unwrap_or_default();
        frame.ops
    }

    /// Opens the root frame. Must be called before the draw closure runs.
    pub fn begin_frame(&mut self) {
        debug_assert!(self.frames.is_empty());
        self.frames.push(Frame::default());
    }
}

/// Shared replay surface implemented by both live [`Cx`] and static [`DrawingCx`].
trait ReplayTarget {
    fn fill(&mut self, path: canvas::Path, paint: Computed<Paint>);
    fn stroke(&mut self, path: canvas::Path, style: StrokeStyle, paint: Computed<Paint>);
    fn glyphs(&mut self, run: GlyphRun, paint: Computed<Paint>);
    #[cfg(feature = "image")]
    fn image(&mut self, image: &CanvasImage, dst: Rect, sampling: Sampling);
    fn clip(&mut self, path: canvas::Path, body: impl FnOnce(&mut Self));
    fn transform(&mut self, transform: Affine2, body: impl FnOnce(&mut Self));
    fn layer(&mut self, layer: Layer, body: impl FnOnce(&mut Self));
}

impl ReplayTarget for Cx {
    fn fill(&mut self, path: canvas::Path, paint: Computed<Paint>) {
        Self::fill(self, path, paint);
    }

    fn stroke(&mut self, path: canvas::Path, style: StrokeStyle, paint: Computed<Paint>) {
        Self::stroke(self, path, style, paint);
    }

    fn glyphs(&mut self, run: GlyphRun, paint: Computed<Paint>) {
        Self::glyphs(self, run, paint);
    }

    #[cfg(feature = "image")]
    fn image(&mut self, image: &CanvasImage, dst: Rect, sampling: Sampling) {
        Self::image_sampled(self, image.source().clone(), dst, sampling);
    }

    fn clip(&mut self, path: canvas::Path, body: impl FnOnce(&mut Self)) {
        Self::clip(self, path, body);
    }

    fn transform(&mut self, transform: Affine2, body: impl FnOnce(&mut Self)) {
        Self::transform(self, transform, body);
    }

    fn layer(&mut self, layer: Layer, body: impl FnOnce(&mut Self)) {
        Self::layer(self, layer, body);
    }
}

impl ReplayTarget for DrawingCx {
    fn fill(&mut self, path: canvas::Path, paint: Computed<Paint>) {
        Self::fill(self, path, paint.snapshot());
    }

    fn stroke(&mut self, path: canvas::Path, style: StrokeStyle, paint: Computed<Paint>) {
        Self::stroke(self, path, &style, paint.snapshot());
    }

    fn glyphs(&mut self, run: GlyphRun, paint: Computed<Paint>) {
        Self::glyphs(self, &run, paint.snapshot());
    }

    #[cfg(feature = "image")]
    fn image(&mut self, image: &CanvasImage, dst: Rect, sampling: Sampling) {
        Self::image_sampled(self, image.source(), dst, sampling);
    }

    fn clip(&mut self, path: canvas::Path, body: impl FnOnce(&mut Self)) {
        Self::clip(self, path, body);
    }

    fn transform(&mut self, transform: Affine2, body: impl FnOnce(&mut Self)) {
        Self::transform(self, transform, body);
    }

    fn layer(&mut self, layer: Layer, body: impl FnOnce(&mut Self)) {
        Self::layer(self, layer, body);
    }
}

/// Replays `ops` into `cx`.
pub fn replay(ops: Vec<Op>, cx: &mut Cx) {
    let mut fonts = HashMap::new();
    for op in ops {
        replay_op(op, cx, &mut fonts);
    }
}

/// Replays `ops` into a static [`DrawingCx`] for offscreen rendering.
#[cfg(test)]
pub fn replay_drawing(ops: Vec<Op>, dcx: &mut DrawingCx) {
    let mut fonts = HashMap::new();
    for op in ops {
        replay_op(op, dcx, &mut fonts);
    }
}

fn replay_op<T: ReplayTarget>(op: Op, target: &mut T, fonts: &mut HashMap<(u64, u32), Font>) {
    match op {
        Op::Fill {
            transform,
            path,
            rule,
            paint,
        } => {
            draw_shaped(target, transform, |t| {
                t.fill(bezpath_to_canvas_path(&path, rule), paint);
            });
        }
        Op::Stroke {
            transform,
            path,
            stroke,
            paint,
        } => {
            draw_shaped(target, transform, |t| {
                t.stroke(
                    bezpath_to_canvas_path(&path, FillRule::NonZero),
                    stroke,
                    paint,
                );
            });
        }
        Op::Glyphs {
            transform,
            font,
            size,
            coords,
            glyphs,
            style,
            paint,
            alpha,
        } => {
            replay_glyphs(
                target, transform, &font, size, &coords, glyphs, style, paint, alpha, fonts,
            );
        }
        #[cfg(feature = "image")]
        Op::Image {
            transform,
            image,
            dst,
            sampling,
        } => {
            let dst = Rect::new(dst.origin(), Size::new(dst.width(), dst.height()));
            draw_shaped(target, transform, |t| {
                t.image(&image, dst, sampling);
            });
        }
        Op::Clip {
            transform,
            path,
            rule,
            body,
        } => {
            let path = bezpath_to_canvas_path(&(transform * path), rule);
            target.clip(path, |t| {
                for op in body {
                    replay_op(op, t, fonts);
                }
            });
        }
        Op::Layer {
            transform,
            path,
            rule,
            layer,
            body,
        } => {
            let path = bezpath_to_canvas_path(&(transform * path), rule);
            target.clip(path, |t| {
                t.layer(layer, |t| {
                    for op in body {
                        replay_op(op, t, fonts);
                    }
                });
            });
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "mirrors Op::Glyphs fields directly without introducing a single-use wrapper"
)]
fn replay_glyphs<T: ReplayTarget>(
    target: &mut T,
    transform: Affine,
    font: &FontData,
    size: f32,
    coords: &[i16],
    glyphs: Arc<[Glyph]>,
    style: GlyphStyle,
    paint: Computed<Paint>,
    alpha: f32,
    fonts: &mut HashMap<(u64, u32), Font>,
) {
    let canvas_font = fonts
        .entry((font.data.id(), font.index))
        .or_insert_with(|| Font::from_bytes(Arc::<[u8]>::from(font.data.data()), font.index))
        .clone();
    let norm_coords: Arc<[f32]> = coords.iter().map(|&c| f32::from(c) / 16384.0).collect();
    let run = GlyphRun::new(canvas_font, size, glyphs)
        .coords(norm_coords)
        .style(style);

    draw_shaped(target, transform, |t| {
        if alpha < 1.0 {
            t.layer(Layer::opacity(alpha), |t| {
                t.glyphs(run, paint);
            });
        } else {
            t.glyphs(run, paint);
        }
    });
}

fn draw_shaped<T: ReplayTarget>(target: &mut T, transform: Affine, body: impl FnOnce(&mut T)) {
    if transform == Affine::IDENTITY {
        body(target);
    } else {
        target.transform(kurbo_to_affine2(transform), body);
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "canvas geometry is authored in f32 points; kurbo coordinates round-trip cleanly"
)]
const fn kurbo_to_affine2(affine: Affine) -> Affine2 {
    let [m00, m10, m01, m11, tx, ty] = affine.as_coeffs();
    Affine2 {
        a: m00 as f32,
        b: m10 as f32,
        c: m01 as f32,
        d: m11 as f32,
        e: tx as f32,
        f: ty as f32,
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "canvas paths are authored in f32 points; kurbo path coordinates round-trip cleanly"
)]
fn bezpath_to_canvas_path(path: &BezPath, rule: FillRule) -> canvas::Path {
    let mut builder = canvas::Path::builder().fill_rule(match rule {
        FillRule::NonZero => canvas::FillRule::NonZero,
        FillRule::EvenOdd => canvas::FillRule::EvenOdd,
    });
    for element in path.elements() {
        builder = match *element {
            PathEl::MoveTo(p) => builder.move_to(Point::new(p.x as f32, p.y as f32)),
            PathEl::LineTo(p) => builder.line_to(Point::new(p.x as f32, p.y as f32)),
            PathEl::QuadTo(c, p) => builder.quad_to(
                Point::new(c.x as f32, c.y as f32),
                Point::new(p.x as f32, p.y as f32),
            ),
            PathEl::CurveTo(c1, c2, p) => builder.cubic_to(
                Point::new(c1.x as f32, c1.y as f32),
                Point::new(c2.x as f32, c2.y as f32),
                Point::new(p.x as f32, p.y as f32),
            ),
            PathEl::ClosePath => builder.close(),
        };
    }
    builder.build()
}
