//! Canvas rendering examples for the visual gallery.

use waterui::app::{App, Windows};
use waterui::graphics::color::Srgb;
use waterui::layout::{Point, Rect, Size};
use waterui::prelude::*;
use waterui::preview;
#[cfg(feature = "image")]
use waterui_canvas::CanvasImage;
use waterui_canvas::{Canvas, Path};

/// Filled rectangle over a dark background.
#[preview(width = 320, height = 200)]
fn fill_rect() -> impl View {
    Canvas::new(|ctx| {
        ctx.set_fill_style(Srgb::BLACK);
        ctx.fill_rect(Rect::from_size(Size::new(ctx.width, ctx.height)));

        ctx.set_fill_style(Srgb::new(1.0, 0.25, 0.1));
        ctx.fill_rect(Rect::new(Point::new(20.0, 16.0), Size::new(100.0, 60.0)));
    })
}

/// Clipped filled circle and stroked circle.
#[preview(width = 320, height = 200)]
fn stroke_and_clip() -> impl View {
    Canvas::new(|ctx| {
        ctx.set_fill_style(Srgb::new(0.09, 0.10, 0.15));
        ctx.fill_rect(Rect::from_size(Size::new(ctx.width, ctx.height)));

        ctx.push_clip_rect(Rect::new(Point::new(8.0, 8.0), Size::new(80.0, 80.0)));
        ctx.set_fill_style(Srgb::new(0.40, 0.85, 0.60));
        ctx.fill_circle(Point::new(48.0, 48.0), 56.0);
        ctx.pop_layer();

        ctx.set_stroke_style(Srgb::new(1.0, 0.84, 0.32));
        ctx.set_line_width(5.0);
        ctx.stroke_circle(Point::new(120.0, 50.0), 34.0);
    })
}

/// Linear gradient fill and closed triangle path.
#[preview(width = 320, height = 200)]
fn gradients_and_path() -> impl View {
    Canvas::new(|ctx| {
        let mut gradient = ctx.create_linear_gradient(0.0, 0.0, ctx.width, ctx.height);
        gradient.add_color_stop(0.0, Srgb::new(0.12, 0.16, 0.28));
        gradient.add_color_stop(1.0, Srgb::new(0.08, 0.38, 0.48));
        ctx.set_fill_style(gradient);
        ctx.fill_rect(Rect::from_size(Size::new(ctx.width, ctx.height)));

        let mut path = Path::new();
        path.move_to(Point::new(160.0, 24.0));
        path.line_to(Point::new(260.0, 168.0));
        path.line_to(Point::new(60.0, 168.0));
        path.close();

        ctx.set_fill_style(Srgb::new(0.95, 0.55, 0.20));
        ctx.fill_path(&path);
        ctx.set_stroke_style(Srgb::WHITE);
        ctx.set_line_width(3.0);
        ctx.stroke_path(&path);
    })
}

/// Drawing a raster `CanvasImage` onto a canvas.
#[cfg(feature = "image")]
#[preview(width = 240, height = 160)]
fn draw_image() -> impl View {
    let mut pixels = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32u32 {
        for x in 0..32u32 {
            let checker = ((x / 8) + (y / 8)) % 2 == 0;
            let rgba = if checker {
                [245u8, 80, 60, 255]
            } else {
                [50u8, 175, 240, 255]
            };
            pixels.extend_from_slice(&rgba);
        }
    }
    let image = CanvasImage::from_rgba_pixels(32, 32, &pixels)
        .expect("static RGBA pixel fixture must construct a CanvasImage");

    Canvas::new(move |ctx| {
        ctx.set_fill_style(Srgb::new(0.11, 0.12, 0.16));
        ctx.fill_rect(Rect::from_size(Size::new(ctx.width, ctx.height)));
        ctx.draw_image_scaled(
            &image,
            Rect::new(Point::new(40.0, 20.0), Size::new(160.0, 120.0)),
        );
    })
}

/// Root view for the canvas example playground.
pub fn app(env: Environment) -> App<impl Windows> {
    App::new(env).window(Window::new("Canvas Examples", fill_rect))
}
