// The whole program is one black window. Nothing is drawn in it yet.

use std::num::NonZeroU32;
use std::rc::Rc;

use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::wayland::WindowAttributesExtWayland;
use winit::window::{Window, WindowId};

struct App {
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
            WindowEvent::Resized(_) => {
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
                buffer.fill(0);
                buffer.present().expect("the window refused the frame");
            }
            _ => {}
        }
    }
}

fn main() {
    let event_loop = EventLoop::new().expect("the desktop has no event loop");
    let mut app = App {
        window: None,
        surface: None,
    };
    event_loop.run_app(&mut app).expect("the window stopped");
}
