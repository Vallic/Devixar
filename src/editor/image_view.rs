//! The image viewer: an image file's tab (PNG, JPEG, GIF, WebP, BMP, TIFF,
//! ICO, Netpbm), and an SVG file's preview beside its code. Fits the image
//! to the tab, or zooms it; shows transparency on a checkerboard; reloads
//! when the file changes.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

actions!(image_view, [ZoomIn, ZoomOut, FitToWindow, ActualSize]);

pub const CONTEXT: &str = "ImageView";

/// Largest image file opened.
pub const MAX_IMAGE: u64 = 128 * 1024 * 1024;

/// Zoom steps, in percent.
const STEPS: &[f32] = &[
    5., 10., 25., 33., 50., 67., 75., 100., 125., 150., 200., 300., 400., 600., 800., 1200., 1600.,
    3200.,
];

pub fn init(cx: &mut App) {
    let context = Some(CONTEXT);
    crate::keymap::bind_built_in(
        cx,
        [
            KeyBinding::new("ctrl-=", ZoomIn, context),
            KeyBinding::new("ctrl-+", ZoomIn, context),
            KeyBinding::new("ctrl-shift-=", ZoomIn, context),
            KeyBinding::new("ctrl--", ZoomOut, context),
            KeyBinding::new("ctrl-0", FitToWindow, context),
            KeyBinding::new("ctrl-1", ActualSize, context),
        ],
    );
}

/// The format of an image file Devixar shows as a picture, from its name.
/// SVG is text: it opens in the editor, with this viewer as its preview.
pub fn raster_format(path: &Path) -> Option<ImageFormat> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    Some(match ext.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" | "jfif" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" | "cur" => ImageFormat::Ico,
        "pbm" | "pgm" | "ppm" | "pnm" => ImageFormat::Pnm,
        _ => return None,
    })
}

pub fn is_svg(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

/// What is behind the image's transparent parts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Backdrop {
    Checkers,
    Light,
    Dark,
}

struct Decoded {
    image: Arc<RenderImage>,
    /// In logical pixels: the image's own size.
    width: f32,
    height: f32,
}

pub struct ImageView {
    focus_handle: FocusHandle,
    path: PathBuf,
    format: ImageFormat,
    /// The file's size, in bytes.
    bytes: u64,
    decoded: Option<Decoded>,
    error: Option<String>,
    /// None: fit the image to the tab (never larger than its own size).
    zoom: Option<f32>,
    backdrop: Backdrop,
    /// The size of the area the image is shown in, from the last frame.
    viewport: Rc<Cell<Size<Pixels>>>,
    scroll: ScrollHandle,
    /// Images no longer shown, to free from the GPU at the next frame.
    retired: Vec<Arc<RenderImage>>,
    load: Option<Task<()>>,
}

impl ImageView {
    /// A viewer for an image file, loading it.
    pub fn new(path: &Path, cx: &mut Context<Self>) -> Self {
        let format = if is_svg(path) {
            ImageFormat::Svg
        } else {
            raster_format(path).unwrap_or(ImageFormat::Png)
        };
        let mut view = ImageView {
            focus_handle: cx.focus_handle(),
            path: path.to_path_buf(),
            format,
            bytes: 0,
            decoded: None,
            error: None,
            zoom: None,
            backdrop: Backdrop::Checkers,
            viewport: Rc::new(Cell::new(Size::default())),
            scroll: ScrollHandle::new(),
            retired: Vec::new(),
            load: None,
        };
        view.reload(cx);
        view
    }

    /// Reads the file again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let read = cx.background_spawn(async move {
            let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
            if meta.len() > MAX_IMAGE {
                return Err(format!(
                    "The image is too large to show ({} MB).",
                    meta.len() / 1024 / 1024
                ));
            }
            std::fs::read(&path).map_err(|e| e.to_string())
        });
        self.load = Some(cx.spawn(async move |this, cx| {
            let bytes = read.await;
            _ = this.update(cx, |this, cx| match bytes {
                Ok(bytes) => this.decode(bytes, None, cx),
                Err(err) => {
                    this.error = Some(err);
                    cx.notify();
                }
            });
        }));
    }

    /// An SVG's text, as it is in the editor: shown once typing pauses.
    pub fn set_svg_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.decode(
            text.as_bytes().to_vec(),
            Some(Duration::from_millis(250)),
            cx,
        );
    }

    fn decode(&mut self, bytes: Vec<u8>, wait: Option<Duration>, cx: &mut Context<Self>) {
        self.bytes = bytes.len() as u64;
        let (format, renderer) = (self.format, cx.svg_renderer());
        self.load = Some(cx.spawn(async move |this, cx| {
            if let Some(wait) = wait {
                cx.background_executor().timer(wait).await;
            }
            let decoded = cx
                .background_spawn(async move { decode(format, &bytes, &renderer) })
                .await;
            _ = this.update(cx, |this, cx| {
                match decoded {
                    Ok(decoded) => {
                        if let Some(old) = this.decoded.replace(decoded) {
                            this.retired.push(old.image);
                        }
                        this.error = None;
                    }
                    // A half-typed SVG keeps showing its last good picture.
                    Err(err) => this.error = Some(err),
                }
                cx.notify();
            });
        }));
    }

    /// Frees the image from the GPU; the tab is closing.
    pub fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load = None;
        for image in self
            .retired
            .drain(..)
            .chain(self.decoded.take().map(|d| d.image))
        {
            cx.drop_image(image, Some(window));
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    /// The scale the image is shown at: its zoom, or the one that fits it.
    fn scale(&self) -> f32 {
        if let Some(zoom) = self.zoom {
            return zoom;
        }
        let Some(decoded) = &self.decoded else {
            return 1.;
        };
        let viewport = self.viewport.get();
        let (width, height) = (
            f32::from(viewport.width) - 32.,
            f32::from(viewport.height) - 32.,
        );
        if width <= 0. || height <= 0. {
            return 1.;
        }
        (width / decoded.width).min(height / decoded.height).min(1.)
    }

    fn step(&mut self, up: bool, cx: &mut Context<Self>) {
        let current = self.scale() * 100.;
        let next = if up {
            STEPS
                .iter()
                .copied()
                .find(|s| *s > current + 0.5)
                .unwrap_or(STEPS[STEPS.len() - 1])
        } else {
            STEPS
                .iter()
                .rev()
                .copied()
                .find(|s| *s < current - 0.5)
                .unwrap_or(STEPS[0])
        };
        self.zoom = Some(next / 100.);
        cx.notify();
    }

    fn on_zoom_in(&mut self, _: &ZoomIn, _: &mut Window, cx: &mut Context<Self>) {
        self.step(true, cx);
    }

    fn on_zoom_out(&mut self, _: &ZoomOut, _: &mut Window, cx: &mut Context<Self>) {
        self.step(false, cx);
    }

    fn on_fit(&mut self, _: &FitToWindow, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom = None;
        cx.notify();
    }

    fn on_actual_size(&mut self, _: &ActualSize, _: &mut Window, cx: &mut Context<Self>) {
        self.zoom = Some(1.);
        cx.notify();
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::shortcuts::{action_key, native_text};
        let wheel = native_text("Ctrl+wheel");
        let tip_out = format!("Zoom out ({}, {wheel})", action_key(&ZoomOut, cx));
        let tip_in = format!("Zoom in ({}, {wheel})", action_key(&ZoomIn, cx));
        let tip_fit = format!("Fit to the tab ({})", action_key(&FitToWindow, cx));
        let tip_actual = format!("Actual size ({})", action_key(&ActualSize, cx));
        let theme = cx.theme();
        let format = match self.format {
            ImageFormat::Svg => "SVG".to_string(),
            ImageFormat::Pnm => "Netpbm".to_string(),
            other => other.extension().to_uppercase(),
        };
        let mut info = Vec::new();
        if let Some(decoded) = &self.decoded {
            let frames = decoded.image.frame_count();
            info.push(format!(
                "{} × {} px",
                decoded.width.round(),
                decoded.height.round()
            ));
            if frames > 1 {
                info.push(format!("{frames} frames"));
            }
        }
        info.push(format);
        if self.format != ImageFormat::Svg {
            info.push(file_size(self.bytes));
        }
        let percent = format!("{}%", (self.scale() * 100.).round());
        let button = |id: &'static str, icon: IconName, tip: String| {
            Button::new(id).icon(icon).xsmall().ghost().tooltip(tip)
        };
        h_flex()
            .flex_none()
            .h_8()
            .px_3()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(info.join(" · ")),
            )
            .when_some(
                self.error.as_ref().filter(|_| self.decoded.is_some()),
                |this, err| {
                    this.child(
                        div()
                            .ml_2()
                            .text_xs()
                            .text_color(theme.danger)
                            .truncate()
                            .child(format!("Not updated: {err}")),
                    )
                },
            )
            .child(div().flex_1())
            .child(
                button("image-zoom-out", IconName::ZoomOut, tip_out).on_click(
                    cx.listener(|this, _, window, cx| this.on_zoom_out(&ZoomOut, window, cx)),
                ),
            )
            .child(
                div()
                    .min_w(px(44.))
                    .text_xs()
                    .text_center()
                    .text_color(theme.muted_foreground)
                    .child(percent),
            )
            .child(
                button("image-zoom-in", IconName::ZoomIn, tip_in).on_click(
                    cx.listener(|this, _, window, cx| this.on_zoom_in(&ZoomIn, window, cx)),
                ),
            )
            .child(
                button("image-fit", IconName::Shrink, tip_fit)
                    .selected(self.zoom.is_none())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.on_fit(&FitToWindow, window, cx)),
                    ),
            )
            .child(
                button("image-actual", IconName::Scan, tip_actual)
                    .selected(self.zoom == Some(1.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_actual_size(&ActualSize, window, cx)
                    })),
            )
            .child(
                button(
                    "image-backdrop",
                    IconName::Contrast,
                    match self.backdrop {
                        Backdrop::Checkers => "Background: checkerboard (click for light)",
                        Backdrop::Light => "Background: light (click for dark)",
                        Backdrop::Dark => "Background: dark (click for checkerboard)",
                    }
                    .to_string(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.backdrop = match this.backdrop {
                        Backdrop::Checkers => Backdrop::Light,
                        Backdrop::Light => Backdrop::Dark,
                        Backdrop::Dark => Backdrop::Checkers,
                    };
                    cx.notify();
                })),
            )
    }
}

impl Focusable for ImageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ImageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.retired.drain(..) {
            cx.drop_image(image, Some(window));
        }
        let theme = cx.theme();
        let (dark_mode, background, muted) = (
            theme.mode.is_dark(),
            theme.background,
            theme.muted_foreground,
        );
        let viewport = self.viewport.clone();
        let this = cx.entity().downgrade();
        // Measures the area, and zooms with Ctrl and the wheel before the
        // area scrolls.
        let measure = canvas(
            move |bounds, window, _| {
                if viewport.get() != bounds.size {
                    viewport.set(bounds.size);
                    window.refresh();
                }
                bounds
            },
            move |_, area, window, _| {
                let this = this.clone();
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture
                        || !event.modifiers.secondary(cx)
                        || !area.contains(&event.position)
                    {
                        return;
                    }
                    let delta = event.delta.pixel_delta(px(20.)).y;
                    if delta == px(0.) {
                        return;
                    }
                    cx.stop_propagation();
                    _ = this.update(cx, |this, cx| this.step(delta > px(0.), cx));
                });
            },
        )
        .absolute()
        .size_full();

        let body = match &self.decoded {
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(muted)
                .child(match &self.error {
                    Some(err) => format!("Can't show this image: {err}"),
                    None => "Loading…".to_string(),
                })
                .into_any_element(),
            Some(decoded) => {
                let scale = self.scale();
                let (width, height) = (
                    (decoded.width * scale).max(1.),
                    (decoded.height * scale).max(1.),
                );
                let area = self.viewport.get();
                let backdrop = self.backdrop;
                let image = decoded.image.clone();
                div()
                    .id("image-scroll")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px((width + 32.).max(f32::from(area.width))))
                            .h(px((height + 32.).max(f32::from(area.height))))
                            .child(
                                div()
                                    .relative()
                                    .flex_none()
                                    .w(px(width))
                                    .h(px(height))
                                    .child(
                                        canvas(
                                            |_, _, _| {},
                                            move |bounds, _, window, _| {
                                                paint_backdrop(bounds, backdrop, dark_mode, window)
                                            },
                                        )
                                        .absolute()
                                        .size_full(),
                                    )
                                    .child(
                                        img(ImageSource::Render(image))
                                            .absolute()
                                            .size_full()
                                            .object_fit(ObjectFit::Fill),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
        };

        v_flex()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_zoom_in))
            .on_action(cx.listener(Self::on_zoom_out))
            .on_action(cx.listener(Self::on_fit))
            .on_action(cx.listener(Self::on_actual_size))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus_handle.focus(window, cx)),
            )
            .size_full()
            .bg(background)
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .child(measure),
            )
    }
}

/// Behind the image: a checkerboard, or a plain light or dark color. Only
/// the visible squares are painted.
fn paint_backdrop(
    bounds: Bounds<Pixels>,
    backdrop: Backdrop,
    dark_mode: bool,
    window: &mut Window,
) {
    let (light, dark) = if dark_mode {
        (rgb(0x3a3d44), rgb(0x2b2d33))
    } else {
        (rgb(0xffffff), rgb(0xe4e6eb))
    };
    match backdrop {
        Backdrop::Light => window.paint_quad(fill(bounds, rgb(0xffffff))),
        Backdrop::Dark => window.paint_quad(fill(bounds, rgb(0x1e1f22))),
        Backdrop::Checkers => {
            window.paint_quad(fill(bounds, light));
            let cell = px(10.);
            let Some(visible) =
                Some(bounds.intersect(&window.content_mask().bounds)).filter(|b| !b.is_empty())
            else {
                return;
            };
            let first_col = ((visible.left() - bounds.left()) / cell).floor() as i64;
            let last_col = ((visible.right() - bounds.left()) / cell).ceil() as i64;
            let first_row = ((visible.top() - bounds.top()) / cell).floor() as i64;
            let last_row = ((visible.bottom() - bounds.top()) / cell).ceil() as i64;
            for row in first_row..last_row {
                for col in first_col..last_col {
                    if (row + col) % 2 == 0 {
                        continue;
                    }
                    let origin = point(
                        bounds.left() + cell * col as f32,
                        bounds.top() + cell * row as f32,
                    );
                    let square = Bounds::new(origin, size(cell, cell)).intersect(&bounds);
                    window.paint_quad(fill(square, dark));
                }
            }
        }
    }
}

/// Decodes an image; an SVG is drawn large enough to stay sharp when zoomed.
fn decode(format: ImageFormat, bytes: &[u8], renderer: &SvgRenderer) -> Result<Decoded, String> {
    if format != ImageFormat::Svg {
        let image = Image::from_bytes(format, bytes.to_vec())
            .to_image_data(renderer.clone())
            .map_err(|e| e.to_string())?;
        let size = image.size(0);
        if image.frame_count() == 0 || size.width.0 == 0 {
            return Err("the image is empty".into());
        }
        return Ok(Decoded {
            width: size.width.0 as f32,
            height: size.height.0 as f32,
            image,
        });
    }
    let svg = renderer.parse_svg(bytes).map_err(|e| e.to_string())?;
    // At scale 1, GPUI draws an SVG at SMOOTH_SVG_SCALE_FACTOR times its size.
    let first = renderer
        .render_parsed(&svg, SvgSize::ScaleFactor(1.))
        .map_err(|e| e.to_string())?;
    let measured = first.size(0);
    let (width, height) = (
        measured.width.0 as f32 / SMOOTH_SVG_SCALE_FACTOR,
        measured.height.0 as f32 / SMOOTH_SVG_SCALE_FACTOR,
    );
    if width < 1. || height < 1. {
        return Err("the SVG has no size".into());
    }
    // Small drawings (icons) are drawn again, up to 2048 pixels across.
    let longest = width.max(height) * SMOOTH_SVG_SCALE_FACTOR;
    let image = if longest < 2048. {
        let scale = (2048. / longest).min(32.);
        renderer
            .render_parsed(&svg, SvgSize::ScaleFactor(scale))
            .map_err(|e| e.to_string())?
    } else {
        first
    };
    Ok(Decoded {
        image,
        width,
        height,
    })
}

fn file_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1024 * 1024 => format!("{:.1} MB", b as f64 / 1024. / 1024.),
        b if b >= 1024 => format!("{:.0} KB", b as f64 / 1024.),
        b => format!("{b} bytes"),
    }
}

#[cfg(test)]
mod tests {
    use super::{file_size, is_svg, raster_format};
    use gpui_kit::ImageFormat;
    use std::path::Path;

    #[test]
    fn image_files_are_known_by_name() {
        assert_eq!(raster_format(Path::new("logo.PNG")), Some(ImageFormat::Png));
        assert_eq!(
            raster_format(Path::new("a/photo.jpeg")),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            raster_format(Path::new("favicon.ico")),
            Some(ImageFormat::Ico)
        );
        assert_eq!(
            raster_format(Path::new("icon.svg")),
            None,
            "SVG opens as text"
        );
        assert_eq!(raster_format(Path::new("Makefile")), None);
        assert!(is_svg(Path::new("x/Icon.SVG")));
        assert_eq!(file_size(2048), "2 KB");
        assert_eq!(file_size(3 * 1024 * 1024 + 300_000), "3.3 MB");
    }
}
