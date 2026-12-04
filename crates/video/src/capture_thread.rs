use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::Duration;

use meta_deck_capture::{Capture, CursorMode, Duplicator, Frame, InterruptHandle, display_names};
use tracing::error;

use crate::display::{DisplayShared, capture_config, refresh_displays, reset_display};
use crate::event::Event;
use crate::settings::{ClientConfig, VideoSettings};
use crate::thread_util::{ThreadPriority, adjust_thread_priority, set_thread_name};

const REINIT_WAIT: Duration = Duration::from_millis(20);

pub struct CaptureShared {
    pub reinit_event: Event<bool>,
    display: Mutex<Weak<DisplayShared>>,
    running: AtomicBool,
    interrupt: Mutex<Option<InterruptHandle>>,
}

impl CaptureShared {
    pub fn new() -> Self {
        Self {
            reinit_event: Event::new(),
            display: Mutex::new(Weak::new()),
            running: AtomicBool::new(true),
            interrupt: Mutex::new(None),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        let interrupt = self
            .interrupt
            .lock()
            .expect("interrupt mutex is not poisoned");
        if let Some(handle) = interrupt.as_ref() {
            handle.interrupt();
        }
    }

    pub fn display(&self) -> Option<Arc<DisplayShared>> {
        self.display
            .lock()
            .expect("display mutex is not poisoned")
            .upgrade()
    }

    fn publish(&self, display: &Arc<DisplayShared>, duplicator: &Duplicator) {
        *self.display.lock().expect("display mutex is not poisoned") = Arc::downgrade(display);
        let mut interrupt = self
            .interrupt
            .lock()
            .expect("interrupt mutex is not poisoned");
        *interrupt = Some(duplicator.interrupt_handle());
        if !self.is_running() {
            duplicator.interrupt_handle().interrupt();
        }
    }
}

impl Default for CaptureShared {
    fn default() -> Self {
        Self::new()
    }
}

pub struct CaptureThreadArgs<'a> {
    pub shared: &'a CaptureShared,
    pub settings: &'a VideoSettings,
    pub config: ClientConfig,
    pub images: Event<Frame>,
    pub switch_display: Event<i32>,
    pub display_cursor: &'a AtomicBool,
}

struct ExitGuard<'a> {
    shared: &'a CaptureShared,
    images: Event<Frame>,
}

impl Drop for ExitGuard<'_> {
    fn drop(&mut self) {
        self.shared.stop();
        self.images.stop();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureOutcome {
    Reinit,
    Stop,
}

fn capture_until_stop(duplicator: &mut Duplicator, args: &CaptureThreadArgs<'_>) -> CaptureOutcome {
    let mut capture_loop = duplicator.capture_loop();
    loop {
        let cursor = if args.display_cursor.load(Ordering::SeqCst) {
            CursorMode::Show
        } else {
            CursorMode::Hide
        };

        match capture_loop.next(cursor) {
            Capture::Frame(frame) => args.images.raise(frame),
            Capture::Timeout => {}
            Capture::Reinit => return CaptureOutcome::Reinit,
            Capture::Interrupted => return CaptureOutcome::Stop,
            Capture::Error(source) => {
                error!("Capture failed: {source}");
                return CaptureOutcome::Stop;
            }
        }

        if !args.shared.is_running() {
            return CaptureOutcome::Stop;
        }

        if args.switch_display.peek() {
            return CaptureOutcome::Reinit;
        }
    }
}

fn wait_for_display_release(display: &Arc<DisplayShared>, args: &CaptureThreadArgs<'_>) {
    while Arc::strong_count(display) != 1 && args.shared.is_running() {
        let _ = args.images.try_pop();
        thread::sleep(REINIT_WAIT);
    }
}

pub fn capture_thread(args: &CaptureThreadArgs<'_>) {
    let _guard = ExitGuard {
        shared: args.shared,
        images: args.images.clone(),
    };

    let mut names: Vec<String> = Vec::new();
    let mut display_index: i32 = -1;
    refresh_displays(
        &mut names,
        &mut display_index,
        &args.settings.output_name,
        display_names,
    );

    let initial_config = capture_config(
        args.settings,
        &args.config,
        &names[usize::try_from(display_index).expect("display index is set by refresh")],
    );
    let mut duplicator = match Duplicator::new(&initial_config) {
        Ok(duplicator) => Some(duplicator),
        Err(source) => {
            error!("Display initialization failed: {source}");
            return;
        }
    };
    let mut display = {
        let duplicator = duplicator.as_ref().expect("duplicator was just created");
        let display = Arc::new(DisplayShared::from_duplicator(duplicator));
        args.shared.publish(&display, duplicator);
        Some(display)
    };

    set_thread_name("video::capture");
    adjust_thread_priority(ThreadPriority::Critical);

    while args.shared.is_running() {
        let outcome = capture_until_stop(
            duplicator
                .as_mut()
                .expect("duplicator exists while capturing"),
            args,
        );
        if outcome == CaptureOutcome::Stop {
            return;
        }

        args.shared.reinit_event.raise(true);

        if let Some(current) = display.as_ref() {
            wait_for_display_release(current, args);
        }

        while args.shared.is_running() {
            duplicator = None;
            drop(display.take());

            refresh_displays(
                &mut names,
                &mut display_index,
                &args.settings.output_name,
                display_names,
            );

            if let Some(requested) = args.switch_display.try_pop() {
                display_index = requested.clamp(0, names.len() as i32 - 1);
            }

            let name = &names[usize::try_from(display_index).expect("display index is set")];
            reset_display(&mut duplicator, args.settings, &args.config, name);
            if duplicator.is_some() {
                break;
            }
        }

        let Some(new_duplicator) = duplicator.as_ref() else {
            return;
        };
        let new_display = Arc::new(DisplayShared::from_duplicator(new_duplicator));
        args.shared.publish(&new_display, new_duplicator);
        display = Some(new_display);

        args.shared.reinit_event.reset();
    }
}
