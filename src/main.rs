#[cfg(target_os = "mochios")]
mod consent;
mod input;
#[cfg(target_os = "linux")]
mod linux_launch;
mod model;
#[cfg(target_os = "mochios")]
mod native_launch;
mod pending_input;
#[cfg(mochios_pty_launch_probe_310)]
#[path = "../../../services/posix/tests/support/pty_launch_terminal_310.rs"]
mod pty_launch_probe;
mod session;
mod settings;
#[cfg(target_os = "mochios")]
mod stdio_access;
mod terminal_view;
mod transport;

mod ui;
mod workspace;
use appcore::prelude::*;
use std::rc::Rc;
use std::{cell::RefCell, collections::BTreeMap};
type Windows = RefCell<BTreeMap<WindowId, Rc<ui::Core>>>;

struct TerminalApp {
    windows: Rc<Windows>,
}

impl TerminalApp {
    fn core(&self, id: WindowId) -> Rc<ui::Core> {
        self.windows
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| {
                let (settings, warning) = settings::Settings::load();
                let profile = settings.default_profile;
                ui::Core::for_window(id, Rc::downgrade(&self.windows), settings, profile, warning)
            })
            .clone()
    }
}
impl App for TerminalApp {
    type Body = ui::TerminalUi;
    fn new() -> Self {
        Self {
            windows: Rc::default(),
        }
    }
    fn window(&self) -> WindowOptions {
        self.window_for(WindowId::PRIMARY)
    }
    fn window_for(&self, window: WindowId) -> WindowOptions {
        WindowOptions::new(self.core(window).window_title())
            .size_profile(appcore::viewkit::app::WindowProfile::Workspace)
            .resizable(true)
    }
    fn body(&self, context: &ViewContext) -> Self::Body {
        self.body_for(WindowId::PRIMARY, context)
    }
    fn body_for(&self, window: WindowId, _: &ViewContext) -> Self::Body {
        ui::TerminalUi {
            core: self.core(window),
        }
    }
    #[cfg(target_os = "mochios")]
    fn protected_presentation_for_window(
        &self,
        window: WindowId,
    ) -> Option<viewkit::platform::ProtectedPresentation> {
        self.windows
            .borrow()
            .get(&window)?
            .consent
            .borrow()
            .binding()
    }
    #[cfg(target_os = "mochios")]
    fn protected_presentation_failed(&mut self, window: WindowId) {
        if let Some(core) = self.windows.borrow().get(&window) {
            core.consent.borrow_mut().withdraw();
        }
    }
    fn next_update_at(&self, window: WindowId) -> Option<std::time::Instant> {
        self.windows.borrow().get(&window)?.next_poll.get()
    }
    fn update_window(&mut self, window: WindowId) -> bool {
        self.windows
            .borrow()
            .get(&window)
            .is_some_and(|core| core.poll())
    }
    fn close_requested(&mut self) -> bool {
        self.windows
            .borrow()
            .values()
            .all(|core| core.request_close())
    }
    fn close_requested_for_window(&mut self, window: WindowId) -> bool {
        if self
            .windows
            .borrow()
            .get(&window)
            .is_some_and(|core| !core.request_close())
        {
            return false;
        }
        self.windows.borrow_mut().remove(&window);
        true
    }
}
fn main() -> Result<(), ViewKitError> {
    #[cfg(mochios_pty_launch_probe_310)]
    pty_launch_probe::run();
    appcore::run::<TerminalApp>()
}
