use std::{cell::RefCell, path::Path, rc::Rc};
use windows::{
    core::{w, Result},
    Win32::{
        Foundation::{D2DERR_RECREATE_TARGET, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Imaging::*,
        },
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    },
};
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn cx(self) -> f32 {
        self.x + self.w * 0.5
    }
    pub fn cy(self) -> f32 {
        self.y + self.h * 0.5
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }
    pub fn inset(self, x: f32, y: f32) -> Self {
        rect(
            self.x + x,
            self.y + y,
            (self.w - x * 2.).max(0.),
            (self.h - y * 2.).max(0.),
        )
    }
    pub fn offset(self, x: f32, y: f32) -> Self {
        rect(self.x + x, self.y + y, self.w, self.h)
    }
    fn bounds(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.right(),
            bottom: self.bottom(),
        }
    }
    fn rounded(self, radius: f32) -> D2D1_ROUNDED_RECT {
        let radius = radius.min(self.w.min(self.h) * 0.5);
        D2D1_ROUNDED_RECT {
            rect: self.bounds(),
            radiusX: radius,
            radiusY: radius,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Color(u32, f32);
pub const fn rgb(hex: u32) -> Color {
    Color(hex, 1.)
}
impl Color {
    pub const BLACK: Self = rgb(0);
    pub fn alpha(self, opacity: f32) -> Self {
        Self(self.0, opacity)
    }
    fn value(self) -> D2D1_COLOR_F {
        let channel = |shift| ((self.0 >> shift) & 255u32) as f32 / 255.;
        D2D1_COLOR_F {
            r: channel(16),
            g: channel(8),
            b: channel(0),
            a: self.1,
        }
    }
}

pub struct Bitmap {
    pub w: u32,
    pub h: u32,
    bytes: Vec<u8>,
    upload: RefCell<Option<(ID2D1RenderTarget, ID2D1Bitmap)>>,
}

impl Bitmap {
    pub fn new(w: u32, h: u32, bytes: Vec<u8>) -> Rc<Self> {
        Rc::new(Self {
            w,
            h,
            bytes,
            upload: RefCell::new(None),
        })
    }

    fn surface(&self, target: &ID2D1RenderTarget) -> Result<ID2D1Bitmap> {
        let mut upload = self.upload.borrow_mut();
        if let Some((owner, bitmap)) = upload.as_ref() {
            if owner == target {
                return Ok(bitmap.clone());
            }
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.,
            dpiY: 96.,
        };
        let bitmap = unsafe {
            target.CreateBitmap(
                D2D_SIZE_U {
                    width: self.w,
                    height: self.h,
                },
                Some(self.bytes.as_ptr().cast()),
                self.w * 4,
                &props,
            )?
        };
        *upload = Some((target.clone(), bitmap.clone()));
        Ok(bitmap)
    }
}

pub struct Renderer {
    factory: ID2D1Factory,
    fonts: IDWriteFactory,
    hwnd: HWND,
    target: Option<ID2D1HwndRenderTarget>,
}

impl Renderer {
    pub fn new(hwnd: HWND) -> Result<Self> {
        unsafe {
            Ok(Self {
                factory: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                fonts: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                hwnd,
                target: None,
            })
        }
    }

    pub fn reset(&mut self) {
        self.target = None;
    }

    pub fn draw(&mut self, size: Rect, scale: f32, paint: impl Fn(&Canvas)) -> Result<()> {
        let pixels = D2D_SIZE_U {
            width: (size.w * scale).round() as u32,
            height: (size.h * scale).round() as u32,
        };
        for _ in 0..2 {
            if self.target.is_none() {
                let props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd: self.hwnd,
                    pixelSize: pixels,
                    ..Default::default()
                };
                self.target = Some(unsafe {
                    self.factory
                        .CreateHwndRenderTarget(&Default::default(), &props)?
                });
            }
            let target = self.target.as_ref().unwrap();
            let result = self.render(target, size, scale, &paint);
            if !result
                .as_ref()
                .is_err_and(|error| error.code() == D2DERR_RECREATE_TARGET)
            {
                return result;
            }
            self.reset();
        }
        Err(D2DERR_RECREATE_TARGET.into())
    }

    fn render(
        &self,
        target: &ID2D1RenderTarget,
        size: Rect,
        scale: f32,
        paint: &impl Fn(&Canvas),
    ) -> Result<()> {
        unsafe {
            target.SetDpi(96. * scale, 96. * scale);
            let brush = target.CreateSolidColorBrush(&Color::BLACK.value(), None)?;
            let canvas = Canvas {
                target,
                fonts: &self.fonts,
                factory: &self.factory,
                brush,
                size,
            };
            target.BeginDraw();
            target.Clear(Some(&Color::BLACK.value()));
            paint(&canvas);
            target.EndDraw(None, None)
        }
    }

    pub fn snapshot(
        &self,
        path: &Path,
        size: Rect,
        scale: f32,
        paint: impl Fn(&Canvas),
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let w = (size.w * scale).round() as u32;
        let h = (size.h * scale).round() as u32;
        let mut pixels = vec![0; (w * h * 4) as usize];
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bitmap =
                wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let target = self
                .factory
                .CreateWicBitmapRenderTarget(&bitmap, &Default::default())?;
            self.render(&target, size, scale, &paint)?;
            drop(target);
            bitmap.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        }
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        image::save_buffer(path, &pixels, w, h, image::ColorType::Rgba8)?;
        Ok(())
    }
}

pub struct Canvas<'a> {
    target: &'a ID2D1RenderTarget,
    fonts: &'a IDWriteFactory,
    factory: &'a ID2D1Factory,
    brush: ID2D1SolidColorBrush,
    size: Rect,
}

impl Canvas<'_> {
    pub fn layer(&self, alpha: f32, dy: f32, draw: impl FnOnce()) {
        self.offset_layer(alpha, 0., dy, draw);
    }
    pub fn offset_layer(&self, alpha: f32, dx: f32, dy: f32, draw: impl FnOnce()) {
        if alpha <= 0. {
            return;
        }
        if alpha >= 1. && dy == 0. && dx == 0. {
            draw();
            return;
        }
        unsafe {
            let Ok(layer) = self.target.CreateLayer(None) else {
                draw();
                return;
            };
            let mut original = Matrix3x2::default();
            self.target.GetTransform(&mut original);
            let mut translated = original;
            translated.M31 += dx;
            translated.M32 += dy;
            self.target.SetTransform(&translated);
            self.target.PushLayer(
                &D2D1_LAYER_PARAMETERS {
                    contentBounds: self.area().bounds(),
                    opacity: alpha,
                    maskTransform: original,
                    ..Default::default()
                },
                &layer,
            );
            draw();
            self.target.PopLayer();
            self.target.SetTransform(&original);
        }
    }
    pub fn area(&self) -> Rect {
        self.size
    }

    fn ink(&self, color: Color) -> &ID2D1SolidColorBrush {
        unsafe {
            self.brush.SetColor(&color.value());
        }
        &self.brush
    }

    pub fn fill(&self, bounds: Rect, radius: f32, color: Color) {
        unsafe {
            self.target
                .FillRoundedRectangle(&bounds.rounded(radius), self.ink(color));
        }
    }

    pub fn stroke(&self, bounds: Rect, radius: f32, width: f32, color: Color) {
        unsafe {
            self.target
                .DrawRoundedRectangle(&bounds.rounded(radius), self.ink(color), width, None);
        }
    }

    pub fn circle(&self, x: f32, y: f32, r: f32, color: Color) {
        self.fill(rect(x - r, y - r, r * 2., r * 2.), r, color);
    }

    pub fn clip(&self, bounds: Rect) {
        unsafe {
            self.target
                .PushAxisAlignedClip(&bounds.bounds(), D2D1_ANTIALIAS_MODE_ALIASED);
        }
    }
    pub fn unclip(&self) {
        unsafe {
            self.target.PopAxisAlignedClip();
        }
    }

    pub fn fill_gradient(
        &self,
        bounds: Rect,
        radius: f32,
        stops: &[(f32, Color)],
        horizontal: bool,
    ) {
        let stops: Vec<_> = stops
            .iter()
            .map(|(position, c)| D2D1_GRADIENT_STOP {
                position: *position,
                color: c.value(),
            })
            .collect();
        let axis = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 {
                X: bounds.x,
                Y: bounds.y,
            },
            endPoint: if horizontal {
                Vector2 {
                    X: bounds.right(),
                    Y: bounds.y,
                }
            } else {
                Vector2 {
                    X: bounds.x,
                    Y: bounds.bottom(),
                }
            },
        };
        unsafe {
            if let Ok(collection) = self.target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) {
                if let Ok(brush) = self
                    .target
                    .CreateLinearGradientBrush(&axis, None, &collection)
                {
                    self.target
                        .FillRoundedRectangle(&bounds.rounded(radius), &brush);
                }
            }
        }
    }

    pub fn brand(&self, mark: Rect, color: Color) {
        let point = |x: f32, y: f32| Vector2 {
            X: mark.x + x,
            Y: mark.y + y,
        };
        let parts = [
            vec![
                point(0., 29.),
                point(14., 3.),
                point(22., 3.),
                point(8., 29.),
            ],
            vec![
                point(13., 29.),
                point(26., 5.),
                point(30., 13.),
                point(25., 22.),
                point(35., 22.),
                point(31., 29.),
            ],
        ];
        unsafe {
            let Ok(path) = self.factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = path.Open() else { return };
            for points in parts {
                sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&points[1..]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            if sink.Close().is_ok() {
                self.target.FillGeometry(&path, self.ink(color), None);
            }
        }
    }

    fn layout(
        &self,
        text: &str,
        size: f32,
        weight: u16,
        icon: bool,
        bounds: Rect,
    ) -> Result<IDWriteTextLayout> {
        let font = if icon {
            w!("Segoe MDL2 Assets")
        } else {
            w!("Segoe UI")
        };
        unsafe {
            let format = self.fonts.CreateTextFormat(
                font,
                None,
                DWRITE_FONT_WEIGHT(weight.into()),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-US"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            self.fonts.CreateTextLayout(
                &text.encode_utf16().collect::<Vec<_>>(),
                &format,
                bounds.w,
                bounds.h,
            )
        }
    }

    pub fn measure(&self, text: &str, size: f32, weight: u16) -> f32 {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        if let Ok(layout) = self.layout(text, size, weight, false, self.size) {
            let _ = unsafe { layout.GetMetrics(&mut metrics) };
        }
        metrics.widthIncludingTrailingWhitespace
    }

    pub fn text(
        &self,
        text: &str,
        bounds: Rect,
        size: f32,
        weight: u16,
        color: Color,
        center: bool,
    ) {
        if let Ok(layout) = self.layout(text, size, weight, false, bounds) {
            self.write(&layout, bounds, color, center);
        }
    }

    fn write(&self, layout: &IDWriteTextLayout, bounds: Rect, color: Color, center: bool) {
        unsafe {
            if center {
                let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            self.target.DrawTextLayout(
                Vector2 {
                    X: bounds.x,
                    Y: bounds.y,
                },
                layout,
                self.ink(color),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }

    pub fn icon(&self, glyph: char, bounds: Rect, size: f32, color: Color) {
        if let Ok(layout) = self.layout(&glyph.to_string(), size, 400, true, bounds) {
            self.write(&layout, bounds, color, true);
        }
    }

    pub fn image(&self, bitmap: &Bitmap, bounds: Rect, radius: f32, opacity: f32) {
        let Ok(surface) = bitmap.surface(self.target) else {
            return;
        };
        let scale = (bounds.w / bitmap.w as f32).max(bounds.h / bitmap.h as f32);
        let props = D2D1_BRUSH_PROPERTIES {
            opacity,
            transform: Matrix3x2 {
                M11: scale,
                M12: 0.,
                M21: 0.,
                M22: scale,
                M31: bounds.cx() - bitmap.w as f32 * scale * 0.5,
                M32: bounds.cy() - bitmap.h as f32 * scale * 0.5,
            },
        };
        unsafe {
            if let Ok(brush) = self.target.CreateBitmapBrush(&surface, None, Some(&props)) {
                self.target
                    .FillRoundedRectangle(&bounds.rounded(radius), &brush);
            }
        }
    }

    pub fn image_fit(&self, bitmap: &Bitmap, bounds: Rect, opacity: f32) {
        let Ok(surface) = bitmap.surface(self.target) else {
            return;
        };
        let scale = (bounds.w / bitmap.w as f32).min(bounds.h / bitmap.h as f32);
        let (w, h) = (bitmap.w as f32 * scale, bitmap.h as f32 * scale);
        let dest = rect(bounds.cx() - w * 0.5, bounds.cy() - h * 0.5, w, h).bounds();
        unsafe {
            self.target.DrawBitmap(
                &surface,
                Some(&dest),
                opacity,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }
}
