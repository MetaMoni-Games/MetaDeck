use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::audio_sink::{AudioControl, SinkInfo, SinkSettings};

struct Shared {
    context: Arc<AudioContext>,
    count: usize,
}

static CONTEXT: Mutex<Option<Shared>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct AudioContext {
    control: Option<Mutex<AudioControl>>,
    sink: SinkInfo,
    sink_flag: AtomicBool,
    restore_sink: AtomicBool,
}

impl AudioContext {
    fn start(settings: &SinkSettings) -> Self {
        let mut context = Self {
            control: None,
            sink: SinkInfo::default(),
            sink_flag: AtomicBool::new(false),
            restore_sink: AtomicBool::new(false),
        };
        let control = AudioControl::new(settings.clone())
            .ok()
            .and_then(|control| control.sink_info().map(|sink| (control, sink)));
        match control {
            Some((control, sink)) => {
                context.sink = sink;
                context.control = Some(Mutex::new(control));
            }
            None => tracing::warn!("There will be no audio"),
        }
        context
    }

    fn stop(&self) {
        if !self.restore_sink.load(Ordering::Acquire) {
            return;
        }
        let Some(control) = self.control.as_ref() else {
            return;
        };
        let mut control = lock(control);
        let sink = if self.sink.host.is_empty() {
            control.configured_sink().to_owned()
        } else {
            self.sink.host.clone()
        };
        if !sink.is_empty() {
            control.set_sink(&sink);
        }
    }

    pub fn sink(&self) -> &SinkInfo {
        &self.sink
    }

    pub fn control(&self) -> Option<MutexGuard<'_, AudioControl>> {
        self.control.as_ref().map(lock)
    }

    pub fn claim_default_sink(&self) -> bool {
        !self.sink_flag.swap(true, Ordering::AcqRel)
    }

    pub fn set_restore_sink(&self, restore: bool) {
        self.restore_sink.store(restore, Ordering::Release);
    }
}

pub struct AudioContextRef {
    context: Arc<AudioContext>,
}

impl AudioContextRef {
    pub fn acquire(settings: &SinkSettings) -> Self {
        let mut shared = lock(&CONTEXT);
        let entry = shared.get_or_insert_with(|| Shared {
            context: Arc::new(AudioContext::start(settings)),
            count: 0,
        });
        entry.count += 1;
        Self {
            context: Arc::clone(&entry.context),
        }
    }

    pub fn shared(&self) -> Arc<AudioContext> {
        Arc::clone(&self.context)
    }
}

impl Deref for AudioContextRef {
    type Target = AudioContext;

    fn deref(&self) -> &AudioContext {
        &self.context
    }
}

impl Drop for AudioContextRef {
    fn drop(&mut self) {
        let mut shared = lock(&CONTEXT);
        let Some(entry) = shared.as_mut() else {
            return;
        };
        entry.count -= 1;
        if entry.count == 0
            && let Some(entry) = shared.take()
        {
            entry.context.stop();
        }
    }
}
