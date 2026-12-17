// One black window. The Bruno cover stands in the first place of the shelf.
// A click on that cover opens a white page, centered in the black window.
// The wheel and the arrow keys turn that page sideways.
// The path is fixed on purpose: this step shows one book, not a shelf of choices.

use std::collections::HashMap;
use std::io::Read;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fontdue::{Font, FontSettings};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::keyboard::{Key, NamedKey};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Window, WindowId};

const BOOK: &str = "/home/iordanvs/Desktop/Giordano Bruno.nox";
const ROMAN: &str = "/usr/share/fonts/noto/NotoSerif-Regular.ttf";
const ITALIC: &str = "/usr/share/fonts/noto/NotoSerif-Italic.ttf";
const BOLD: &str = "/usr/share/fonts/noto/NotoSerif-Bold.ttf";
const BOLD_ITALIC: &str = "/usr/share/fonts/noto/NotoSerif-BoldItalic.ttf";

const COVER_W: f64 = 200.0;
const GAP: f64 = 16.0;
const MARGIN: f64 = 28.0;

const TEXT_PX: f64 = 18.0;
const PAGE_MARGIN: f64 = 36.0;
const MEASURE: f64 = 640.0;
const PAGE_FRAME: f64 = 48.0;
const PAGE_RATIO: f64 = 0.66;
const PAPER: u32 = 0x00FF_FFFF;
const INK_R: u32 = 0;
const INK_G: u32 = 0;
const INK_B: u32 = 0;
const TURN: Duration = Duration::from_millis(180);

struct Cover {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
}

struct Placed {
    bold: bool,
    italic: bool,
    ch: char,
    x: f32,
}

struct Line {
    at: usize,
    glyphs: Vec<Placed>,
    px: f32,
    ascent: f32,
    line_h: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Body,
    Title,
    Label,
    Place,
}

struct Faces<'a> {
    roman: &'a Font,
    italic: &'a Font,
    bold: &'a Font,
    bold_italic: &'a Font,
}

impl Faces<'_> {
    fn pick(&self, bold: bool, italic: bool) -> &Font {
        match (bold, italic) {
            (true, true) => self.bold_italic,
            (true, false) => self.bold,
            (false, true) => self.italic,
            (false, false) => self.roman,
        }
    }
}

struct Look {
    px: f32,
    ascent: f32,
    line_h: f32,
    bold: bool,
    center: bool,
}

struct Frame {
    px: f32,
    margin_x: f32,
    margin_y: f32,
    measure: f32,
    room: f32,
}

struct Page {
    start: usize,
    end: usize,
    lines: Vec<Line>,
    width: u32,
    height: u32,
    margin_x: f32,
    margin_y: f32,
    /// The sheet, drawn once. A turn copies this picture.
    picture: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Mark {
    at: usize,
    role: Role,
    italic: bool,
}

struct Spread {
    width: u32,
    height: u32,
    scale_bits: u64,
    current: Page,
    next: Option<Page>,
    prev: Option<Page>,
}

struct Glide {
    from: f64,
    to: f64,
    started: Instant,
}

struct App {
    cover: Cover,
    words: String,
    marks: Vec<Mark>,
    roman: Font,
    italic: Font,
    bold: Font,
    bold_italic: Font,
    window: Option<Rc<Window>>,
    surface: Option<Surface<Rc<Window>, Rc<Window>>>,
    cursor: (f64, f64),
    reading: bool,
    /// Byte where the settled page begins. A resize keeps this place.
    place: usize,
    /// Pixels toward the next page. Positive slides the current page left.
    shift: f64,
    spread: Option<Spread>,
    glide: Option<Glide>,
    pending: i32,
    dragging: bool,
    quiet: Option<Instant>,
    rasters: HashMap<(bool, bool, u32, char), Raster>,
}

struct Raster {
    xmin: i32,
    ymin: i32,
    width: usize,
    height: usize,
    bitmap: Vec<u8>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("nox")
                    .with_name("nox", "nox")
                    .with_inner_size(LogicalSize::new(960.0, 600.0)),
            )
            .expect("the desktop did not open a window");

        let window = Rc::new(window);
        let context = Context::new(window.clone()).expect("the window has no drawing surface");
        let surface = Surface::new(&context, window.clone()).expect("the window cannot be drawn on");

        window.request_redraw();
        self.window = Some(window);
        self.surface = Some(surface);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x, position.y);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.open_if_cover_hit(),
            WindowEvent::MouseWheel { delta, phase, .. } => self.turn_page(delta, phase),
            WindowEvent::KeyboardInput { event, .. } => self.arrow_page(event),
            WindowEvent::RedrawRequested => self.redraw(),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.advance(event_loop);
    }
}

impl App {
    fn open_if_cover_hit(&mut self) {
        if self.reading {
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        let (x, y, w, h) = cover_slot(window.scale_factor(), &self.cover);
        let (cx, cy) = self.cursor;
        let on_cover = cx >= x as f64 && cx < (x + w) as f64 && cy >= y as f64 && cy < (y + h) as f64;
        if !on_cover {
            return;
        }
        self.reading = true;
        self.place = 0;
        self.shift = 0.0;
        self.spread = None;
        window.request_redraw();
    }

    fn arrow_page(&mut self, event: KeyEvent) {
        if !self.reading || event.state != ElementState::Pressed {
            return;
        }
        let dir = match event.logical_key {
            Key::Named(NamedKey::ArrowRight) => 1,
            Key::Named(NamedKey::ArrowLeft) => -1,
            _ => return,
        };
        let Some(window) = self.window.clone() else {
            return;
        };
        let width = window.inner_size().width as f64;
        if width <= 0.0 {
            return;
        }
        self.nudge(dir, width);
    }

    fn turn_page(&mut self, delta: MouseScrollDelta, phase: TouchPhase) {
        if !self.reading {
            return;
        }
        let Some(window) = self.window.clone() else {
            return;
        };
        let width = window.inner_size().width as f64;
        if width <= 0.0 {
            return;
        }
        match delta {
            MouseScrollDelta::LineDelta(x, y) => {
                let toward_next = if x.abs() >= y.abs() { -x } else { -y };
                if toward_next > 0.0 {
                    self.nudge(1, width);
                } else if toward_next < 0.0 {
                    self.nudge(-1, width);
                }
            }
            MouseScrollDelta::PixelDelta(pos) => {
                if phase == TouchPhase::Started {
                    self.glide = None;
                    self.pending = 0;
                }
                // A positive wheel delta moves the text down or right, back toward earlier pages.
                self.shift -= pos.x + pos.y;
                self.clamp_shift(width);
                self.dragging = true;
                self.quiet = Some(Instant::now());
                window.request_redraw();
            }
        }
    }

    fn nudge(&mut self, dir: i32, width: f64) {
        if self.glide.is_some() {
            self.pending = dir.signum();
            return;
        }
        let target = if dir > 0 { width } else { -width };
        self.glide_to(target, width);
    }

    fn glide_to(&mut self, target: f64, width: f64) {
        self.ensure_spread(width.round() as u32, self.window_height(), self.window_scale());
        if target > 0.0 && self.spread.as_ref().is_none_or(|spread| spread.next.is_none()) {
            return;
        }
        if target < 0.0 && self.place == 0 {
            return;
        }
        if target < 0.0 {
            self.ensure_prev();
        }
        self.dragging = false;
        self.quiet = None;
        self.glide = Some(Glide {
            from: self.shift,
            to: target,
            started: Instant::now(),
        });
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn advance(&mut self, event_loop: &ActiveEventLoop) {
        let Some(window) = self.window.clone() else {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        };
        let width = window.inner_size().width as f64;
        if self.dragging {
            if self.quiet.is_some_and(|quiet| quiet.elapsed() >= Duration::from_millis(90)) {
                let commit = width * 0.18;
                self.dragging = false;
                self.quiet = None;
                if self.shift > commit {
                    self.glide_to(width, width);
                } else if self.shift < -commit {
                    self.glide_to(-width, width);
                } else {
                    self.glide_to(0.0, width);
                }
            }
        }
        if let Some(glide) = &self.glide {
            let t = glide.started.elapsed().as_secs_f64() / TURN.as_secs_f64();
            if t >= 1.0 {
                self.shift = glide.to;
                self.glide = None;
                self.finish_glide(width);
            } else {
                let t = t * t * (3.0 - 2.0 * t);
                self.shift = glide.from + (glide.to - glide.from) * t;
                window.request_redraw();
                event_loop.set_control_flow(ControlFlow::wait_duration(Duration::from_millis(16)));
                return;
            }
        }
        if self.pending != 0 && self.glide.is_none() {
            let dir = self.pending;
            self.pending = 0;
            self.nudge(dir, width);
        }
        if self.glide.is_some() || self.dragging {
            window.request_redraw();
            event_loop.set_control_flow(ControlFlow::wait_duration(Duration::from_millis(16)));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn finish_glide(&mut self, width: f64) {
        if self.shift >= width - 1.0 {
            self.commit_forward();
        } else if self.shift <= -width + 1.0 {
            self.commit_back();
        } else {
            self.shift = 0.0;
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn commit_forward(&mut self) {
        let Some(spread) = &mut self.spread else {
            self.shift = 0.0;
            return;
        };
        let Some(arrived) = spread.next.take() else {
            self.shift = 0.0;
            return;
        };
        let left = std::mem::replace(&mut spread.current, arrived);
        spread.prev = Some(left);
        self.place = spread.current.start;
        self.shift = 0.0;
        let end = spread.current.end;
        let width = spread.width;
        let height = spread.height;
        let scale = f64::from_bits(spread.scale_bits);
        let mut next = if end < self.words.len() {
            Some(layout_sheet(
                &self.words,
                end,
                &self.roman,
                &self.italic,
                &self.bold,
                &self.bold_italic,
                &self.marks,
                width,
                height,
                scale,
            ))
        } else {
            None
        };
        if let Some(page) = &mut next {
            stamp_page(
                page,
                &self.roman,
                &self.italic,
                &self.bold,
                &self.bold_italic,
                &mut self.rasters,
            );
        }
        if let Some(spread) = &mut self.spread {
            spread.next = next;
        }
    }

    fn commit_back(&mut self) {
        let Some(spread) = &mut self.spread else {
            self.shift = 0.0;
            return;
        };
        let Some(prev) = spread.prev.take() else {
            self.shift = 0.0;
            return;
        };
        let left = std::mem::replace(&mut spread.current, prev);
        spread.next = Some(left);
        self.place = spread.current.start;
        self.shift = 0.0;
        let start = self.place;
        let width = spread.width;
        let height = spread.height;
        let scale = f64::from_bits(spread.scale_bits);
        let (_, _, page_w, page_h) = sheet_box(width, height, scale);
        let mut prev = if start > 0 {
            page_before(
                &self.words,
                start,
                &self.roman,
                &self.italic,
                &self.bold,
                &self.bold_italic,
                &self.marks,
                page_w,
                page_h,
                scale,
            )
        } else {
            None
        };
        if let Some(page) = &mut prev {
            stamp_page(
                page,
                &self.roman,
                &self.italic,
                &self.bold,
                &self.bold_italic,
                &mut self.rasters,
            );
        }
        if let Some(spread) = &mut self.spread {
            spread.prev = prev;
        }
    }

    fn redraw(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let size = window.inner_size();
        let scale = window.scale_factor();
        let Some(width) = NonZeroU32::new(size.width) else {
            return;
        };
        let Some(height) = NonZeroU32::new(size.height) else {
            return;
        };
        if self.reading {
            self.ensure_spread(width.get(), height.get(), scale);
            self.clamp_shift(width.get() as f64);
        }
        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        surface.resize(width, height).expect("the window refused a size");
        let mut buffer = surface.buffer_mut().expect("the window refused a frame");
        if self.reading {
            buffer.fill(0);
            let shift = self.shift;
            let window_w = width.get() as f64;
            let (page_x, page_y, _, _) = sheet_box(width.get(), height.get(), scale);
            let spread = self.spread.as_ref().expect("the book has no page");
            blit_picture(
                &mut buffer,
                width.get(),
                height.get(),
                &spread.current.picture,
                spread.current.width,
                spread.current.height,
                page_x - shift,
                page_y,
            );
            if shift > 0.0 {
                if let Some(next) = &spread.next {
                    blit_picture(
                        &mut buffer,
                        width.get(),
                        height.get(),
                        &next.picture,
                        next.width,
                        next.height,
                        page_x + window_w - shift,
                        page_y,
                    );
                }
            } else if shift < 0.0 {
                if let Some(prev) = &spread.prev {
                    blit_picture(
                        &mut buffer,
                        width.get(),
                        height.get(),
                        &prev.picture,
                        prev.width,
                        prev.height,
                        page_x - window_w - shift,
                        page_y,
                    );
                }
            }
        } else {
            paint_shelf(&mut buffer, width.get(), height.get(), scale, &self.cover);
        }
        buffer.present().expect("the window refused the frame");
    }

    fn ensure_spread(&mut self, width: u32, height: u32, scale: f64) {
        let scale = sane_scale(scale);
        let bits = scale.to_bits();
        let same = self.spread.as_ref().is_some_and(|spread| {
            spread.width == width && spread.height == height && spread.scale_bits == bits
        });
        if same {
            return;
        }
        if self.spread.as_ref().is_some_and(|spread| spread.scale_bits != bits) {
            self.rasters.clear();
        }
        self.shift = 0.0;
        self.glide = None;
        self.pending = 0;
        self.dragging = false;
        let mut current = layout_sheet(
            &self.words,
            self.place,
            &self.roman,
            &self.italic,
            &self.bold,
            &self.bold_italic,
            &self.marks,
            width,
            height,
            scale,
        );
        let mut next = if current.end < self.words.len() {
            Some(layout_sheet(
                &self.words,
                current.end,
                &self.roman,
                &self.italic,
                &self.bold,
                &self.bold_italic,
                &self.marks,
                width,
                height,
                scale,
            ))
        } else {
            None
        };
        let (_, _, page_w, page_h) = sheet_box(width, height, scale);
        let mut prev = if current.start > 0 {
            page_before(
                &self.words,
                current.start,
                &self.roman,
                &self.italic,
                &self.bold,
                &self.bold_italic,
                &self.marks,
                page_w,
                page_h,
                scale,
            )
        } else {
            None
        };
        stamp_page(&mut current, &self.roman, &self.italic, &self.bold, &self.bold_italic, &mut self.rasters);
        if let Some(page) = &mut next {
            stamp_page(page, &self.roman, &self.italic, &self.bold, &self.bold_italic, &mut self.rasters);
        }
        if let Some(page) = &mut prev {
            stamp_page(page, &self.roman, &self.italic, &self.bold, &self.bold_italic, &mut self.rasters);
        }
        self.place = current.start;
        self.spread = Some(Spread {
            width,
            height,
            scale_bits: bits,
            current,
            next,
            prev,
        });
    }

    fn ensure_prev(&mut self) {
        if self.place == 0 || self.spread.as_ref().is_some_and(|spread| spread.prev.is_some()) {
            return;
        }
        let Some(spread) = &self.spread else {
            return;
        };
        let width = spread.width;
        let height = spread.height;
        let scale = f64::from_bits(spread.scale_bits);
        let (_, _, page_w, page_h) = sheet_box(width, height, scale);
        let mut prev = page_before(
            &self.words,
            self.place,
            &self.roman,
            &self.italic,
            &self.bold,
            &self.bold_italic,
            &self.marks,
            page_w,
            page_h,
            scale,
        );
        if let Some(page) = &mut prev {
            stamp_page(page, &self.roman, &self.italic, &self.bold, &self.bold_italic, &mut self.rasters);
        }
        if let Some(spread) = &mut self.spread {
            spread.prev = prev;
        }
    }

    fn clamp_shift(&mut self, width: f64) {
        if self.shift < 0.0 {
            self.ensure_prev();
        }
        let min = if self.place == 0 { 0.0 } else { -width };
        let max = if self.spread.as_ref().is_some_and(|spread| spread.next.is_some()) {
            width
        } else {
            0.0
        };
        if self.shift < min {
            self.shift = min;
        }
        if self.shift > max {
            self.shift = max;
        }
    }

    fn window_height(&self) -> u32 {
        self.window.as_ref().map(|window| window.inner_size().height).unwrap_or(600)
    }

    fn window_scale(&self) -> f64 {
        self.window.as_ref().map(|window| window.scale_factor()).unwrap_or(1.0)
    }
}

fn sane_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
}

/// The white page, centered in the black window. Wider windows keep the book shape
/// and leave the extra black at the sides.
fn sheet_box(width: u32, height: u32, scale: f64) -> (f64, f64, u32, u32) {
    let scale = sane_scale(scale);
    let frame = (PAGE_FRAME * scale).max(8.0);
    let max_w = (width as f64 - frame * 2.0).max(1.0);
    let max_h = (height as f64 - frame * 2.0).max(1.0);
    let mut page_h = max_h;
    let mut page_w = page_h * PAGE_RATIO;
    if page_w > max_w {
        page_w = max_w;
        page_h = page_w / PAGE_RATIO;
    }
    let page_w = page_w.round().max(1.0) as u32;
    let page_h = page_h.round().max(1.0) as u32;
    let x = (width as f64 - page_w as f64) / 2.0;
    let y = (height as f64 - page_h as f64) / 2.0;
    (x, y, page_w, page_h)
}

fn layout_sheet(
    words: &str,
    start: usize,
    roman: &Font,
    italic: &Font,
    bold: &Font,
    bold_italic: &Font,
    marks: &[Mark],
    width: u32,
    height: u32,
    scale: f64,
) -> Page {
    let faces = Faces { roman, italic, bold, bold_italic };
    let (_, _, page_w, page_h) = sheet_box(width, height, scale);
    layout_page(words, start, &faces, marks, page_w, page_h, scale)
}

fn cover_slot(scale: f64, cover: &Cover) -> (u32, u32, u32, u32) {
    let scale = sane_scale(scale);
    let margin = (MARGIN * scale).round().max(0.0) as u32;
    let dest_w = (COVER_W * scale).round().max(1.0) as u32;
    let dest_h = ((dest_w as u64 * cover.height as u64) / cover.width.max(1) as u64).max(1) as u32;
    (margin, margin, dest_w, dest_h)
}

fn paint_shelf(buffer: &mut [u32], width: u32, height: u32, scale: f64, cover: &Cover) {
    buffer.fill(0);

    let scale = sane_scale(scale);
    let margin = (MARGIN * scale).round().max(0.0) as u32;
    let gap = (GAP * scale).round().max(1.0) as u32;
    let dest_w = (COVER_W * scale).round().max(1.0) as u32;
    let dest_h = ((dest_w as u64 * cover.height as u64) / cover.width.max(1) as u64).max(1) as u32;
    let stride = dest_w + gap;
    let inner = width.saturating_sub(margin.saturating_mul(2));
    let places = if inner < dest_w { 1 } else { 1 + (inner - dest_w) / stride };

    let books = 1u32;
    for i in 0..books {
        let col = i % places;
        let shelf = i / places;
        let origin_x = margin + col * stride;
        let origin_y = margin + shelf * (dest_h + gap);
        blit_cover(buffer, width, height, cover, origin_x, origin_y, dest_w, dest_h);
    }
}

fn blit_cover(
    buffer: &mut [u32],
    width: u32,
    height: u32,
    cover: &Cover,
    origin_x: u32,
    origin_y: u32,
    dest_w: u32,
    dest_h: u32,
) {
    if origin_x >= width || origin_y >= height {
        return;
    }
    for y in 0..dest_h {
        let dest_y = origin_y + y;
        if dest_y >= height {
            break;
        }
        let src_y = ((y as u64 * cover.height as u64) / dest_h as u64) as u32;
        let row = dest_y * width;
        for x in 0..dest_w {
            let dest_x = origin_x + x;
            if dest_x >= width {
                break;
            }
            let src_x = ((x as u64 * cover.width as u64) / dest_w as u64) as u32;
            buffer[(row + dest_x) as usize] = cover.pixels[(src_y * cover.width + src_x) as usize];
        }
    }
}

struct Tok {
    italic: bool,
    ch: char,
    w: f32,
    at: usize,
}

fn frame_for(roman: &Font, width: u32, height: u32, scale: f64) -> Frame {
    let scale = sane_scale(scale);
    let px = (TEXT_PX * scale) as f32;
    let base_line = match roman.horizontal_line_metrics(px) {
        Some(metrics) => metrics.new_line_size,
        None => px * 1.2,
    };
    let line_h = (base_line * 1.15).max(1.0);
    let margin_x = (PAGE_MARGIN * scale).max(8.0) as f32;
    let margin_y = margin_x;
    let mut measure = width as f32 - margin_x * 2.0;
    let cap = (MEASURE * scale) as f32;
    if measure > cap {
        measure = cap;
    }
    if measure < px * 4.0 {
        measure = (width as f32 * 0.9).max(px);
    }
    let room = (height as f32 - margin_y * 2.0).max(line_h);
    Frame {
        px,
        margin_x,
        margin_y,
        measure,
        room,
    }
}

fn layout_page(words: &str, start: usize, faces: &Faces, marks: &[Mark], width: u32, height: u32, scale: f64) -> Page {
    let frame = frame_for(faces.roman, width, height, scale);
    let start = floor_char(words, start.min(words.len()));
    let (lines, end) = break_lines(words, start, &frame, faces, marks, frame.room, usize::MAX);
    Page {
        start,
        end,
        lines,
        width,
        height,
        margin_x: frame.margin_x,
        margin_y: frame.margin_y,
        picture: Vec::new(),
    }
}

fn page_before(
    words: &str,
    start: usize,
    roman: &Font,
    italic: &Font,
    bold: &Font,
    bold_italic: &Font,
    marks: &[Mark],
    width: u32,
    height: u32,
    scale: f64,
) -> Option<Page> {
    let faces = Faces { roman, italic, bold, bold_italic };
    if start == 0 {
        return None;
    }
    let frame = frame_for(faces.roman, width, height, scale);
    let mut window = 8 * 1024;
    let mut seen = usize::MAX;
    loop {
        let from = source_line_start(words, floor_char(words, start.saturating_sub(window)));
        if from == seen {
            return Some(layout_page(words, 0, &faces, marks, width, height, scale));
        }
        seen = from;
        let (lines, _) = break_lines(words, from, &frame, &faces, marks, f32::MAX, start);
        if lines.is_empty() {
            if from == 0 {
                return None;
            }
            window = window.saturating_mul(2).max(start);
            continue;
        }
        let mut used = 0.0f32;
        let mut from_idx = lines.len();
        for index in (0..lines.len()).rev() {
            let line_h = lines[index].line_h;
            if from_idx != lines.len() && used + line_h > frame.room + 0.5 {
                break;
            }
            used += line_h;
            from_idx = index;
        }
        if from_idx > 0 || from == 0 {
            return Some(layout_page(words, lines[from_idx].at, &faces, marks, width, height, scale));
        }
        window = window.saturating_mul(2).max(start);
    }
}

fn break_lines(
    words: &str,
    start: usize,
    frame: &Frame,
    faces: &Faces,
    marks: &[Mark],
    max_height: f32,
    stop_before: usize,
) -> (Vec<Line>, usize) {
    let looks = looks_for(frame, faces);
    let mut widths: HashMap<(bool, bool, u32, char), f32> = HashMap::new();
    let mut lines = Vec::new();
    let mut line: Vec<Tok> = Vec::new();
    let mut line_w = 0.0f32;
    let mut line_at: Option<usize> = None;
    let mut italic_on = italic_near(words, marks, start);
    let mut last_space: Option<usize> = None;
    let mut byte = start;

    for ch in words[start..].chars() {
        let at = byte;
        byte += ch.len_utf8();
        if at >= stop_before {
            return (lines, at);
        }
        if ch == '\r' {
            continue;
        }
        // The file marks author italics with ‹ ›. The reader draws those words
        // in italic and does not draw the marks.
        if ch == '\u{2039}' {
            italic_on = true;
            continue;
        }
        if ch == '\u{203a}' {
            italic_on = false;
            continue;
        }
        if ch == '\n' {
            let begin = line_at.unwrap_or(at);
            let role = role_at(&marks, begin);
            if !emit(&mut lines, &mut line, begin, true, role, &looks, frame.measure, max_height) {
                return (lines, begin);
            }
            line_w = 0.0;
            line_at = None;
            last_space = None;
            continue;
        }

        let role = role_at(&marks, at);
        let look = &looks[role as usize];
        let px_bits = look.px.to_bits();
        let w = *widths.entry((look.bold, italic_on, px_bits, ch)).or_insert_with(|| {
            faces.pick(look.bold, italic_on).metrics(ch, look.px).advance_width
        });
        if ch != ' ' && line_w + w > frame.measure && !line.is_empty() {
            let begin = line_at.unwrap_or(at);
            if let Some(space) = last_space {
                let mut rest = line.split_off(space + 1);
                line.pop();
                if !emit(&mut lines, &mut line, begin, false, role, &looks, frame.measure, max_height) {
                    return (lines, begin);
                }
                while rest.first().is_some_and(|tok| tok.ch == ' ') {
                    rest.remove(0);
                }
                line = rest;
                line_w = line.iter().map(|tok| tok.w).sum();
                line_at = line.first().map(|tok| tok.at);
            } else {
                if !emit(&mut lines, &mut line, begin, false, role, &looks, frame.measure, max_height) {
                    return (lines, begin);
                }
                line_w = 0.0;
                line_at = None;
            }
            last_space = None;
            if !line.is_empty() && !fits(&lines, look.line_h, max_height) {
                let end = line[0].at;
                return (lines, end);
            }
        }
        if line_at.is_none() {
            line_at = Some(at);
        }
        if ch == ' ' {
            last_space = Some(line.len());
        }
        line.push(Tok { italic: italic_on, ch, w, at });
        line_w += w;
    }

    if !line.is_empty() {
        let begin = line_at.unwrap_or(start);
        let role = role_at(&marks, begin);
        if !emit(&mut lines, &mut line, begin, false, role, &looks, frame.measure, max_height) {
            return (lines, begin);
        }
    }
    (lines, words.len())
}

fn fits(lines: &[Line], line_h: f32, max_height: f32) -> bool {
    lines.is_empty() || lines.iter().map(|line| line.line_h).sum::<f32>() + line_h <= max_height + 0.5
}

fn emit(
    lines: &mut Vec<Line>,
    line: &mut Vec<Tok>,
    begin: usize,
    keep_empty: bool,
    role: Role,
    looks: &[Look; 4],
    measure: f32,
    max_height: f32,
) -> bool {
    let look = if line.is_empty() { &looks[Role::Body as usize] } else { &looks[role as usize] };
    if !fits(lines, look.line_h, max_height) {
        return false;
    }
    if line.is_empty() {
        if keep_empty {
            lines.push(Line {
                at: begin,
                glyphs: Vec::new(),
                px: look.px,
                ascent: look.ascent,
                line_h: look.line_h,
            });
        }
        return true;
    }
    while line.last().is_some_and(|tok| tok.ch == ' ') {
        line.pop();
    }
    let width = line.iter().map(|tok| tok.w).sum::<f32>();
    let shift = if look.center { ((measure - width) / 2.0).max(0.0) } else { 0.0 };
    let mut x = shift;
    let mut glyphs = Vec::with_capacity(line.len());
    for tok in line.drain(..) {
        glyphs.push(Placed {
            bold: look.bold,
            italic: tok.italic,
            ch: tok.ch,
            x,
        });
        x += tok.w;
    }
    lines.push(Line {
        at: begin,
        glyphs,
        px: look.px,
        ascent: look.ascent,
        line_h: look.line_h,
    });
    true
}

fn looks_for(frame: &Frame, faces: &Faces) -> [Look; 4] {
    let body = look_at(frame.px, false, false, faces.roman);
    let title = look_at(frame.px * 1.45, true, true, faces.bold);
    let label = look_at(frame.px * 1.05, true, true, faces.bold);
    let place = look_at(frame.px * 0.92, false, true, faces.roman);
    [body, title, label, place]
}

fn look_at(px: f32, bold: bool, center: bool, font: &Font) -> Look {
    let (ascent, base_line) = match font.horizontal_line_metrics(px) {
        Some(metrics) => (metrics.ascent, metrics.new_line_size),
        None => (px * 0.8, px * 1.2),
    };
    Look {
        px,
        ascent,
        line_h: (base_line * 1.15).max(1.0),
        bold,
        center,
    }
}

fn mark_paragraphs(words: &str) -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut after_chapter = false;
    let mut italic = false;
    let mut start = 0usize;
    let bytes = words.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'\n' && index + 1 < bytes.len() && bytes[index + 1] == b'\n' {
            if start < index {
                let role = classify(&words[start..index], after_chapter);
                after_chapter = role == Role::Label;
                marks.push(Mark { at: start, role, italic });
                italic = italic_scan(&words[start..index], italic);
            }
            index += 2;
            start = index;
            continue;
        }
        index += 1;
    }
    if start < words.len() {
        marks.push(Mark {
            at: start,
            role: classify(&words[start..], after_chapter),
            italic,
        });
    }
    marks
}

fn classify(text: &str, after_chapter: bool) -> Role {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown: String = flat.chars().filter(|ch| *ch != '\u{2039}' && *ch != '\u{203a}').collect();
    let shown = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    if shown.starts_with("CHAPTER ") {
        return Role::Label;
    }
    if after_chapter {
        return Role::Title;
    }
    if shown.starts_with("Prologue:")
        || shown.starts_with("Epilogue:")
        || shown.starts_with("Appendix:")
        || shown == "A Note on Translation"
        || shown == "Notes"
        || shown == "Bibliography"
        || shown == "Index"
    {
        return Role::Title;
    }
    let letters: Vec<char> = shown.chars().filter(|ch| ch.is_alphabetic()).collect();
    if letters.len() >= 4 && letters.iter().all(|ch| ch.is_uppercase()) && shown.chars().count() < 100 {
        return Role::Place;
    }
    Role::Body
}

fn role_at(marks: &[Mark], at: usize) -> Role {
    match marks.binary_search_by_key(&at, |mark| mark.at) {
        Ok(index) => marks[index].role,
        Err(0) => Role::Body,
        Err(index) => marks[index - 1].role,
    }
}

fn italic_near(words: &str, marks: &[Mark], start: usize) -> bool {
    let start = start.min(words.len());
    let (from, on) = match marks.binary_search_by_key(&start, |mark| mark.at) {
        Ok(index) => return marks[index].italic,
        Err(0) => (0, false),
        Err(index) => (marks[index - 1].at, marks[index - 1].italic),
    };
    italic_scan(&words[from..start], on)
}

fn italic_scan(text: &str, mut on: bool) -> bool {
    for ch in text.chars() {
        if ch == '\u{2039}' {
            on = true;
        } else if ch == '\u{203a}' {
            on = false;
        }
    }
    on
}

fn floor_char(words: &str, mut index: usize) -> usize {
    if index > words.len() {
        return words.len();
    }
    while index > 0 && !words.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn source_line_start(words: &str, index: usize) -> usize {
    let index = floor_char(words, index.min(words.len()));
    match words[..index].rfind('\n') {
        Some(newline) => newline + 1,
        None => 0,
    }
}

fn stamp_page(
    page: &mut Page,
    roman: &Font,
    italic: &Font,
    bold: &Font,
    bold_italic: &Font,
    rasters: &mut HashMap<(bool, bool, u32, char), Raster>,
) {
    let faces = Faces { roman, italic, bold, bold_italic };
    page.picture = stamp(page, &faces, rasters);
}

fn stamp(page: &Page, faces: &Faces, rasters: &mut HashMap<(bool, bool, u32, char), Raster>) -> Vec<u32> {
    let mut picture = vec![0; (page.width as usize).saturating_mul(page.height as usize)];
    paint_page(&mut picture, page.width, page.height, page, 0.0, 0.0, faces, rasters);
    picture
}

fn blit_picture(
    buffer: &mut [u32],
    width: u32,
    height: u32,
    picture: &[u32],
    pic_w: u32,
    pic_h: u32,
    origin_x: f64,
    origin_y: f64,
) {
    if picture.is_empty() || pic_w == 0 || pic_h == 0 {
        return;
    }
    let x0 = origin_x.round() as i32;
    let y0 = origin_y.round() as i32;
    for row in 0..pic_h {
        let dest_y = y0 + row as i32;
        if dest_y < 0 || dest_y >= height as i32 {
            continue;
        }
        let mut src_x = 0i32;
        let mut dest_x = x0;
        let mut span = pic_w as i32;
        if dest_x < 0 {
            src_x -= dest_x;
            span += dest_x;
            dest_x = 0;
        }
        if dest_x + span > width as i32 {
            span = width as i32 - dest_x;
        }
        if span <= 0 {
            continue;
        }
        let src = row as usize * pic_w as usize + src_x as usize;
        let dest = dest_y as usize * width as usize + dest_x as usize;
        buffer[dest..dest + span as usize].copy_from_slice(&picture[src..src + span as usize]);
    }
}

fn paint_page(
    buffer: &mut [u32],
    width: u32,
    height: u32,
    page: &Page,
    origin_x: f64,
    origin_y: f64,
    faces: &Faces,
    rasters: &mut HashMap<(bool, bool, u32, char), Raster>,
) {
    fill_rect(
        buffer,
        width,
        height,
        origin_x.round() as i32,
        origin_y.round() as i32,
        page.width,
        page.height,
        PAPER,
    );
    let mut top = origin_y as f32 + page.margin_y;
    for line in &page.lines {
        let baseline = top + line.ascent;
        top += line.line_h;
        if baseline < -line.line_h {
            continue;
        }
        if baseline - line.ascent > height as f32 {
            break;
        }
        for glyph in &line.glyphs {
            let px_bits = line.px.to_bits();
            let raster = rasters.entry((glyph.bold, glyph.italic, px_bits, glyph.ch)).or_insert_with(|| {
                let (metrics, bitmap) = faces.pick(glyph.bold, glyph.italic).rasterize(glyph.ch, line.px);
                Raster {
                    xmin: metrics.xmin,
                    ymin: metrics.ymin,
                    width: metrics.width,
                    height: metrics.height,
                    bitmap,
                }
            });
            blit_glyph(
                buffer,
                width,
                height,
                raster,
                (origin_x + page.margin_x as f64 + glyph.x as f64).round() as i32,
                baseline.round() as i32,
            );
        }
    }
}

fn fill_rect(buffer: &mut [u32], width: u32, height: u32, x: i32, y: i32, rect_w: u32, rect_h: u32, color: u32) {
    for row in 0..rect_h {
        let dest_y = y + row as i32;
        if dest_y < 0 || dest_y >= height as i32 {
            continue;
        }
        let dest_row = dest_y as u32 * width;
        for col in 0..rect_w {
            let dest_x = x + col as i32;
            if dest_x < 0 || dest_x >= width as i32 {
                continue;
            }
            buffer[(dest_row + dest_x as u32) as usize] = color;
        }
    }
}

fn blit_glyph(buffer: &mut [u32], width: u32, height: u32, raster: &Raster, pen_x: i32, baseline: i32) {
    if raster.width == 0 || raster.height == 0 {
        return;
    }
    let origin_x = pen_x + raster.xmin;
    let origin_y = baseline - raster.ymin - raster.height as i32;
    for row in 0..raster.height {
        let dest_y = origin_y + row as i32;
        if dest_y < 0 || dest_y >= height as i32 {
            continue;
        }
        let dest_row = dest_y as u32 * width;
        for col in 0..raster.width {
            let dest_x = origin_x + col as i32;
            if dest_x < 0 || dest_x >= width as i32 {
                continue;
            }
            let alpha = raster.bitmap[row * raster.width + col];
            if alpha == 0 {
                continue;
            }
            let index = (dest_row + dest_x as u32) as usize;
            buffer[index] = ink(buffer[index], alpha);
        }
    }
}

fn ink(bg: u32, alpha: u8) -> u32 {
    let a = alpha as u32;
    let inv = 255 - a;
    let r = (INK_R * a + ((bg >> 16) & 255) * inv) / 255;
    let g = (INK_G * a + ((bg >> 8) & 255) * inv) / 255;
    let b = (INK_B * a + (bg & 255) * inv) / 255;
    (r << 16) | (g << 8) | b
}

fn load_font(path: &str) -> Font {
    let bytes = std::fs::read(path).unwrap_or_else(|err| panic!("cannot read {path}: {err}"));
    let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    Font::from_bytes(bytes, FontSettings::default()).unwrap_or_else(|err| panic!("cannot use {path}: {err}"))
}

fn load_book() -> (Cover, String) {
    let file = std::fs::File::open(BOOK).unwrap_or_else(|err| panic!("cannot open {BOOK}: {err}"));
    let mut archive = zip::ZipArchive::new(file).unwrap_or_else(|err| panic!("cannot read {BOOK}: {err}"));

    let mut cover_bytes = Vec::new();
    archive
        .by_name("cover.jpg")
        .unwrap_or_else(|err| panic!("no cover.jpg in {BOOK}: {err}"))
        .read_to_end(&mut cover_bytes)
        .unwrap_or_else(|err| panic!("cannot read cover.jpg: {err}"));
    let image = image::load_from_memory(&cover_bytes)
        .unwrap_or_else(|err| panic!("cover.jpg is not a readable image: {err}"))
        .to_rgba8();
    let (width, height) = image.dimensions();
    let pixels = image
        .pixels()
        .map(|pixel| {
            let [r, g, b, _] = pixel.0;
            ((r as u32) << 16) | ((g as u32) << 8) | b as u32
        })
        .collect();

    let mut word_bytes = Vec::new();
    archive
        .by_name("words.txt")
        .unwrap_or_else(|err| panic!("no words.txt in {BOOK}: {err}"))
        .read_to_end(&mut word_bytes)
        .unwrap_or_else(|err| panic!("cannot read words.txt: {err}"));
    let words = String::from_utf8(word_bytes).unwrap_or_else(|err| panic!("words.txt is not utf-8: {err}"));

    (Cover { width, height, pixels }, words)
}

fn main() {
    let (cover, words) = load_book();
    let marks = mark_paragraphs(&words);
    let event_loop = EventLoop::new().expect("the desktop has no event loop");
    let mut app = App {
        cover,
        words,
        marks,
        roman: load_font(ROMAN),
        italic: load_font(ITALIC),
        bold: load_font(BOLD),
        bold_italic: load_font(BOLD_ITALIC),
        window: None,
        surface: None,
        cursor: (0.0, 0.0),
        reading: false,
        place: 0,
        shift: 0.0,
        spread: None,
        glide: None,
        pending: 0,
        dragging: false,
        quiet: None,
        rasters: HashMap::new(),
    };
    event_loop.run_app(&mut app).expect("the window stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Loaded {
        roman: Font,
        italic: Font,
        bold: Font,
        bold_italic: Font,
    }

    impl Loaded {
        fn new() -> Self {
            Self {
                roman: load_font(ROMAN),
                italic: load_font(ITALIC),
                bold: load_font(BOLD),
                bold_italic: load_font(BOLD_ITALIC),
            }
        }

        fn faces(&self) -> Faces<'_> {
            Faces {
                roman: &self.roman,
                italic: &self.italic,
                bold: &self.bold,
                bold_italic: &self.bold_italic,
            }
        }
    }

    fn laid(words: &str, start: usize, faces: &Faces, marks: &[Mark], width: u32, height: u32) -> Page {
        layout_page(words, start, faces, marks, width, height, 1.0)
    }

    fn before(words: &str, start: usize, faces: &Faces, marks: &[Mark], width: u32, height: u32) -> Option<Page> {
        page_before(
            words,
            start,
            faces.roman,
            faces.italic,
            faces.bold,
            faces.bold_italic,
            marks,
            width,
            height,
            1.0,
        )
    }

    #[test]
    fn italics_are_marks_and_blank_lines_stay() {
        let loaded = Loaded::new();
        let faces = loaded.faces();
        let words = "To Professoressa Hilary\n\nA word ‹italic› here\n";
        let marks = mark_paragraphs(words);
        let page = laid(words, 0, &faces, &marks, 900, 400);
        let line = |n: usize| page.lines[n].glyphs.iter().map(|glyph| glyph.ch).collect::<String>();
        assert_eq!(line(0), "To Professoressa Hilary");
        assert!(page.lines[1].glyphs.is_empty());
        assert_eq!(line(2), "A word italic here");
        assert!(page.lines[2].glyphs.iter().any(|glyph| glyph.italic && glyph.ch == 'i'));
        assert!(page.lines[2].glyphs.iter().any(|glyph| !glyph.italic && glyph.ch == 'A'));
    }

    #[test]
    fn a_capital_t_sits_on_the_baseline() {
        let loaded = Loaded::new();
        let faces = loaded.faces();
        let marks = mark_paragraphs("To");
        let page = laid("To", 0, &faces, &marks, 400, 80);
        let mut rasters = HashMap::new();
        let picture = stamp(&page, &faces, &mut rasters);
        let mut buffer = vec![0u32; 400 * 80];
        blit_picture(&mut buffer, 400, 80, &picture, page.width, page.height, 0.0, 0.0);
        let rows: Vec<usize> = (0..80).filter(|y| (0..400).any(|x| buffer[y * 400 + x] != PAPER)).collect();
        let baseline = (page.margin_y + page.lines[0].ascent).round() as usize;
        assert!(!rows.is_empty(), "T drew nothing");
        assert!(rows[0] < baseline, "T is below its baseline: rows {rows:?} baseline {baseline}");
        assert!(*rows.last().unwrap() <= baseline + 2, "T hangs far below its baseline: rows {rows:?}");
    }

    #[test]
    fn a_page_ends_where_the_next_one_begins() {
        let loaded = Loaded::new();
        let faces = loaded.faces();
        let words = (0..80).map(|n| format!("line {n} of the book")).collect::<Vec<_>>().join("\n");
        let marks = mark_paragraphs(&words);
        let page = laid(&words, 0, &faces, &marks, 400, 200);
        assert!(page.end > page.start);
        assert!(page.end < words.len());
        let next = laid(&words, page.end, &faces, &marks, 400, 200);
        assert_eq!(next.start, page.end);
        let back = before(&words, next.start, &faces, &marks, 400, 200).expect("a previous page");
        assert_eq!(back.start, page.start);
        assert_eq!(back.end, page.end);
        let third = laid(&words, next.end, &faces, &marks, 400, 200);
        let back_two = before(&words, third.start, &faces, &marks, 400, 200).expect("page two");
        assert_eq!(back_two.start, next.start);
        assert_eq!(back_two.end, next.end);
    }

    #[test]
    fn italic_carries_onto_the_next_page() {
        let loaded = Loaded::new();
        let faces = loaded.faces();
        let words = format!("Hello ‹{}› end", "word ".repeat(200));
        let marks = mark_paragraphs(&words);
        let page = laid(&words, 0, &faces, &marks, 320, 180);
        assert!(page.end < words.len());
        let next = laid(&words, page.end, &faces, &marks, 320, 180);
        assert!(next.lines.iter().flat_map(|line| &line.glyphs).any(|glyph| glyph.italic));
    }

    #[test]
    fn names_are_set_apart_from_the_body_and_from_verse() {
        let loaded = Loaded::new();
        let faces = loaded.faces();
        let words = "\
A Note on Translation\n\n\
The translations are all my own.\n\n\
Prologue: The Hooded Friar\n\n\
February 17 marks a holiday.\n\n\
CHAPTER ONE\n\n\
A Most Solemn Act of Justice\n\n\
CAMPO DE' FIORI, ROME\n\n\
Into the woods young Actaeon unleashed\n\n";
        let marks = mark_paragraphs(words);
        let page = laid(words, 0, &faces, &marks, 900, 1400);
        let text = |line: &Line| line.glyphs.iter().map(|glyph| glyph.ch).collect::<String>();
        let find = |needle: &str| {
            page.lines.iter().find(|line| text(line) == needle).unwrap_or_else(|| panic!("missing {needle}"))
        };
        let note = find("A Note on Translation");
        let body = find("The translations are all my own.");
        let prologue = find("Prologue: The Hooded Friar");
        let chapter = find("CHAPTER ONE");
        let title = find("A Most Solemn Act of Justice");
        let place = find("CAMPO DE' FIORI, ROME");
        let verse = find("Into the woods young Actaeon unleashed");
        assert!(note.glyphs[0].bold && note.px > body.px && note.glyphs[0].x > 1.0);
        assert!(!body.glyphs[0].bold && body.glyphs[0].x < 1.0);
        assert!(prologue.glyphs[0].bold && prologue.px > body.px && prologue.glyphs[0].x > 1.0);
        assert!(chapter.glyphs[0].bold && chapter.glyphs[0].x > 1.0 && chapter.px < title.px);
        assert!(title.glyphs[0].bold && title.glyphs[0].x > 1.0);
        assert!(!place.glyphs[0].bold && place.glyphs[0].x > 1.0);
        assert!(!verse.glyphs[0].bold && verse.glyphs[0].x < 1.0);
    }

    #[test]
    fn opening_the_book_measures_two_pages() {
        let (_cover, words) = load_book();
        let loaded = Loaded::new();
        let faces = loaded.faces();
        let marks = mark_paragraphs(&words);
        let started = Instant::now();
        let page = laid(&words, 0, &faces, &marks, 960, 600);
        let next = laid(&words, page.end, &faces, &marks, 960, 600);
        let elapsed = started.elapsed();
        assert!(page.lines.len() < 80, "the first page held the book");
        assert!(next.end < words.len() / 4, "two pages reached {}", next.end);
        assert!(elapsed < Duration::from_millis(80), "two pages took {elapsed:?}");
        let again = laid(&words, page.start, &faces, &marks, 1200, 800);
        assert_eq!(again.start, page.start);
        assert!(again.end >= page.end);
        let mut rasters = HashMap::new();
        let warm = Instant::now();
        let _ = stamp(&page, &faces, &mut rasters);
        let _ = stamp(&next, &faces, &mut rasters);
        let third = laid(&words, next.end, &faces, &marks, 960, 600);
        let _ = stamp(&third, &faces, &mut rasters);
        let late = laid(&words, words.len() / 2, &faces, &marks, 960, 600);
        let back = before(&words, late.end, &faces, &marks, 960, 600).expect("a page in the middle, from the far side");
        assert!(back.end > back.start);
        assert!(back.end <= late.end);
        let turn = warm.elapsed();
        assert!(turn < Duration::from_millis(80), "a later turn took {turn:?}");
    }
}
