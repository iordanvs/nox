// One black window. The Bruno cover stands in the first place of the shelf.
// The cover is a fixed size. The row holds as many places as fit.
// Nothing is clickable yet.
// The path is fixed on purpose: this step shows one book, not a shelf of choices.

use std::io::Read;
use std::num::NonZeroU32;
use std::rc::Rc;

use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Window, WindowId};

const BOOK: &str = "/home/iordanvs/Desktop/Giordano Bruno.nox";

struct Cover {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
}

struct App {
    cover: Cover,
    window: Option<Rc<Window>>,
    surface: Option<Surface<Rc<Window>, Rc<Window>>>,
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
            WindowEvent::RedrawRequested => {
                let Some(window) = &self.window else {
                    return;
                };
                let Some(surface) = self.surface.as_mut() else {
                    return;
                };
                let size = window.inner_size();
                let Some(width) = NonZeroU32::new(size.width) else {
                    return;
                };
                let Some(height) = NonZeroU32::new(size.height) else {
                    return;
                };
                surface.resize(width, height).expect("the window refused a size");
                let mut buffer = surface.buffer_mut().expect("the window refused a frame");
                paint(
                    &mut buffer,
                    width.get(),
                    height.get(),
                    window.scale_factor(),
                    &self.cover,
                );
                buffer.present().expect("the window refused the frame");
            }
            _ => {}
        }
    }
}

const COVER_W: f64 = 200.0;
const GAP: f64 = 16.0;
const MARGIN: f64 = 28.0;

fn paint(buffer: &mut [u32], width: u32, height: u32, scale: f64, cover: &Cover) {
    buffer.fill(0);

    // 200 is a point size. Multiply by the screen scale so the book stays the same
    // size on a dense display. The row is however many of those places fit.
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let margin = (MARGIN * scale).round().max(0.0) as u32;
    let gap = (GAP * scale).round().max(1.0) as u32;
    let dest_w = (COVER_W * scale).round().max(1.0) as u32;
    let dest_h = ((dest_w as u64 * cover.height as u64) / cover.width.max(1) as u64).max(1) as u32;
    let stride = dest_w + gap;
    let inner = width.saturating_sub(margin.saturating_mul(2));
    let places = if inner < dest_w {
        1
    } else {
        1 + (inner - dest_w) / stride
    };

    let books = 1u32;
    for i in 0..books {
        let col = i % places;
        let shelf = i / places;
        let origin_x = margin + col * stride;
        let origin_y = margin + shelf * (dest_h + gap);
        if origin_x >= width || origin_y >= height {
            continue;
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
                let pixel = cover.pixels[(src_y * cover.width + src_x) as usize];
                buffer[(row + dest_x) as usize] = pixel;
            }
        }
    }
}

fn load_cover() -> Cover {
    let file = std::fs::File::open(BOOK).unwrap_or_else(|e| panic!("cannot open {BOOK}: {e}"));
    let mut archive = zip::ZipArchive::new(file).unwrap_or_else(|e| panic!("cannot read {BOOK}: {e}"));
    let mut entry = archive
        .by_name("cover.jpg")
        .unwrap_or_else(|e| panic!("no cover.jpg in {BOOK}: {e}"));
    let mut bytes = Vec::new();
    entry
        .read_to_end(&mut bytes)
        .unwrap_or_else(|e| panic!("cannot read cover.jpg: {e}"));

    let image = image::load_from_memory(&bytes)
        .unwrap_or_else(|e| panic!("cover.jpg is not a readable image: {e}"))
        .to_rgba8();
    let (width, height) = image.dimensions();
    let pixels = image
        .pixels()
        .map(|p| {
            let [r, g, b, _] = p.0;
            ((r as u32) << 16) | ((g as u32) << 8) | b as u32
        })
        .collect();
    Cover {
        width,
        height,
        pixels,
    }
}

fn main() {
    let cover = load_cover();
    let event_loop = EventLoop::new().expect("the desktop has no event loop");
    let mut app = App {
        cover,
        window: None,
        surface: None,
    };
    event_loop.run_app(&mut app).expect("the window stopped");
}
