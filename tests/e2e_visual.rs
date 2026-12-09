//! End-to-end tests for the `canvas` component.
//!
//! The scene tests mount a [`Canvas`] into its [`CanvasView`] leaf the way a
//! backend does and drive rendering through both the Cherenkov GPU engine and
//! the CPU raster engine. The accessibility tests mount the view in the semantic
//! harness and inspect the tree it publishes.

use std::rc::Rc;

use waterui_canvas::Canvas;
use waterui_core::layout::{Point, Rect, Size};
use waterui_core::{AnyView, Environment, Native, View as _};
use waterui_graphics::OffscreenImage;
use waterui_graphics::backend::cherenkov::{
    Engine, FrameTime, Offscreen, OffscreenFormat, Uploads,
};
use waterui_graphics::backend::cherenkov_cpu::{Raster, RasterConfig};
use waterui_graphics::backend::cherenkov_gpu::{Gpu, GpuConfig};
use waterui_graphics::backend::{
    CanvasSession, CanvasView, Rgba8, Rgba16F, SceneCaps, SceneFrame, SceneUpdate,
};
use waterui_graphics::color::Srgb;

fn canvas_fill_rect_view() -> Canvas {
    Canvas::new(|ctx| {
        ctx.set_fill_style(Srgb::BLACK);
        ctx.fill_rect(Rect::from_size(Size::new(ctx.width, ctx.height)));

        ctx.set_fill_style(Srgb::new(1.0, 0.25, 0.1));
        ctx.fill_rect(Rect::new(Point::new(20.0, 16.0), Size::new(100.0, 60.0)));
    })
}

fn canvas_stroke_and_clip_view() -> Canvas {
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

/// Extracts the [`CanvasView`] leaf a mounted [`Canvas`] produces.
fn mounted_view(view: Canvas, env: &Environment) -> CanvasView {
    let leaf = view.body(env).body(env).body(env);
    let any = AnyView::new(leaf);
    let native = any
        .downcast::<Native<CanvasView>>()
        .unwrap_or_else(|_| panic!("Canvas must mount as a Native<CanvasView>"));
    native.into_inner()
}

fn render_view<B: SceneCaps + Uploads<Rgba8> + Uploads<Rgba16F>>(
    engine: &Rc<Engine<B>>,
    view: &mut CanvasView,
    width: u32,
    height: u32,
) -> OffscreenImage {
    let resources = B::resources(Rc::clone(engine));
    let surface = engine
        .surface(
            Offscreen::new((width, height), OffscreenFormat::LinearF16),
            || {},
        )
        .expect("offscreen surface must be created");
    let mut session = CanvasSession::new();
    let frame = SceneFrame::new(
        f32::from(u16::try_from(width).expect("test width fits in u16")),
        f32::from(u16::try_from(height).expect("test height fits in u16")),
        1.0,
        FrameTime::now().instant(),
    );
    let recorded = surface.record(|recorder| {
        let _ = view.record(&mut session, recorder, &resources, frame);
    });
    surface.update(|tx| {
        tx[surface.root()].content(recorded);
    });
    engine.wait_pending_shaders();
    engine
        .render(FrameTime::now())
        .expect("offscreen render must succeed");
    let readback = surface.readback().expect("surface readback must succeed");
    OffscreenImage::from_readback(&readback)
}

fn render_on_both_engines(make_view: impl Fn() -> Canvas) {
    let env = Environment::new();

    let gpu =
        Rc::new(Engine::<Gpu>::new(GpuConfig::default()).expect("GPU engine must initialize"));
    let mut gpu_view = mounted_view(make_view(), &env);
    let gpu_image = render_view(&gpu, &mut gpu_view, 320, 200);
    assert_ne!(gpu_image.pixel(40, 30)[3], 0);

    let cpu = Rc::new(
        Engine::<Raster>::new(RasterConfig::default()).expect("raster engine must initialize"),
    );
    let mut cpu_view = mounted_view(make_view(), &env);
    let cpu_image = render_view(&cpu, &mut cpu_view, 320, 200);
    assert_ne!(cpu_image.pixel(40, 30)[3], 0);
}

#[test]
fn canvas_fill_rect_renders_on_gpu_and_raster() {
    render_on_both_engines(canvas_fill_rect_view);
}

#[test]
fn canvas_stroke_and_clip_renders_on_gpu_and_raster() {
    render_on_both_engines(canvas_stroke_and_clip_view);
}

/// A canvas whose draw closure first reaches for an image when a tracked signal
/// flips shows it on the next frame: the retained surface updates in place and
/// registers the newly visible image on demand.
#[cfg(feature = "image")]
#[test]
fn canvas_draws_an_image_first_seen_on_a_later_frame() {
    let env = Environment::new();
    let show_image = nami::Binding::container(false);
    let pixels: Vec<u8> = [255u8, 0, 0, 255]
        .into_iter()
        .cycle()
        .take(8 * 8 * 4)
        .collect();
    let image = waterui_canvas::CanvasImage::from_rgba_pixels(8, 8, &pixels)
        .expect("test image must be constructible");
    let view = Canvas::with_signal(show_image.clone(), move |ctx, visible| {
        ctx.set_fill_style(Srgb::BLACK);
        ctx.fill_rect(Rect::from_size(Size::new(ctx.width, ctx.height)));
        if visible {
            ctx.draw_image(&image, Point::new(40.0, 40.0));
        }
    });

    let mut view = mounted_view(view, &env);
    let cpu = Rc::new(
        Engine::<Raster>::new(RasterConfig::default()).expect("raster engine must initialize"),
    );
    let resources = Raster::resources(Rc::clone(&cpu));
    let surface = cpu
        .surface(
            Offscreen::new((160, 120), OffscreenFormat::LinearF16),
            || {},
        )
        .expect("offscreen surface must be created");
    let mut session = CanvasSession::new();

    let frame1 = SceneFrame::new(160.0, 120.0, 1.0, FrameTime::now().instant());
    let recorded = surface.record(|recorder| {
        let _ = view.record(&mut session, recorder, &resources, frame1);
    });
    surface.update(|tx| {
        tx[surface.root()].content(recorded);
    });
    cpu.render(FrameTime::now())
        .expect("frame one renders without the image");
    let first = OffscreenImage::from_readback(&surface.readback().expect("readback succeeds"));
    assert_eq!(
        first.pixel(44, 44),
        [0, 0, 0, 255],
        "frame one draws only the black background"
    );

    show_image.set(true);
    let frame2 = SceneFrame::new(160.0, 120.0, 1.0, FrameTime::now().instant());
    match view.prepare(&mut session, &resources, frame2) {
        SceneUpdate::Retained { .. } => {}
        SceneUpdate::Record => {
            let recorded = surface.record(|recorder| {
                let _ = view.record(&mut session, recorder, &resources, frame2);
            });
            surface.update(|tx| {
                tx[surface.root()].content(recorded);
            });
        }
    }
    cpu.render(FrameTime::now())
        .expect("frame two registers and draws the image");
    let second = OffscreenImage::from_readback(&surface.readback().expect("readback succeeds"));
    let [r, g, b, a] = second.pixel(44, 44);
    assert!(
        r > 200 && g < 60 && b < 60 && a > 200,
        "frame two shows the registered image at (44, 44): [{r}, {g}, {b}, {a}]"
    );
}

mod accessibility {
    use waterui::ViewExt as _;
    use waterui::accessibility::AccessibilityRole;
    use waterui::graphics::color::Srgb;
    use waterui::layout::{Point, Rect, Size};
    use waterui_canvas::Canvas;
    use waterui_testing::{Role, SemanticApp};

    fn canvas_fill_rect_view() -> impl waterui::View {
        Canvas::new(|ctx| {
            ctx.set_fill_style(Srgb::new(1.0, 0.25, 0.1));
            ctx.fill_rect(Rect::new(Point::new(20.0, 16.0), Size::new(100.0, 60.0)));
        })
        .size(160.0, 100.0)
        .background(Srgb::BLACK)
        .a11y_role(AccessibilityRole::Image)
        .a11y_label("Filled rect canvas")
    }

    #[waterui::test(canvas_fill_rect_view)]
    fn canvas_fill_rect_exposes_accessibility_node(app: &mut SemanticApp) {
        app.query()
            .role(Role::IMAGE)
            .label("Filled rect canvas")
            .assert_exists();
    }
}
