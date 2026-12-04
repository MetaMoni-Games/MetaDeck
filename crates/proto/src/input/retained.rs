use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use meta_deck_platform::{
    FeedbackSender, GamepadArrival, GamepadBattery, GamepadId, GamepadMotion, GamepadState,
    GamepadTouch, InputPlatform, PenInput, PlatformCaps, TouchInput, TouchPort,
};

use crate::input::client::{self, ClientInput, SharedClient};
use crate::input::config::InputConfig;
use crate::input::gamepad::SlotMask;
use crate::input::handler::InputHandler;

pub type PlatformFactory = Box<dyn FnOnce() -> Box<dyn InputPlatform> + Send>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone)]
pub struct SharedPlatform {
    inner: Arc<Mutex<Box<dyn InputPlatform>>>,
}

impl SharedPlatform {
    pub fn new(platform: Box<dyn InputPlatform>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(platform)),
        }
    }

    fn with<R>(&self, call: impl FnOnce(&mut dyn InputPlatform) -> R) -> R {
        call(lock(&self.inner).as_mut())
    }
}

impl InputPlatform for SharedPlatform {
    fn mouse_location(&mut self) -> Option<(i32, i32)> {
        self.with(|platform| platform.mouse_location())
    }

    fn move_mouse(&mut self, delta_x: i32, delta_y: i32) {
        self.with(|platform| platform.move_mouse(delta_x, delta_y));
    }

    fn move_mouse_in_port(&mut self, touch_port: &TouchPort, delta_x: i32, delta_y: i32) {
        self.with(|platform| platform.move_mouse_in_port(touch_port, delta_x, delta_y));
    }

    fn abs_mouse(&mut self, touch_port: &TouchPort, x: f32, y: f32) {
        self.with(|platform| platform.abs_mouse(touch_port, x, y));
    }

    fn button_mouse(&mut self, button: i32, release: bool) {
        self.with(|platform| platform.button_mouse(button, release));
    }

    fn scroll(&mut self, distance: i32) {
        self.with(|platform| platform.scroll(distance));
    }

    fn hscroll(&mut self, distance: i32) {
        self.with(|platform| platform.hscroll(distance));
    }

    fn keyboard_update(&mut self, modcode: u16, release: bool, flags: u8, extended: bool) {
        self.with(|platform| platform.keyboard_update(modcode, release, flags, extended));
    }

    fn unicode(&mut self, utf8: &[u8]) {
        self.with(|platform| platform.unicode(utf8));
    }

    fn touch_update(&mut self, touch_port: &TouchPort, touch: &TouchInput) {
        self.with(|platform| platform.touch_update(touch_port, touch));
    }

    fn pen_update(&mut self, touch_port: &TouchPort, pen: &PenInput) {
        self.with(|platform| platform.pen_update(touch_port, pen));
    }

    fn alloc_gamepad(
        &mut self,
        id: GamepadId,
        arrival: &GamepadArrival,
        feedback: FeedbackSender,
    ) -> Result<(), String> {
        self.with(|platform| platform.alloc_gamepad(id, arrival, feedback))
    }

    fn rebind_gamepad(&mut self, id: GamepadId, feedback: FeedbackSender) -> Result<(), String> {
        self.with(|platform| platform.rebind_gamepad(id, feedback))
    }

    fn free_gamepad(&mut self, global_index: i32) {
        self.with(|platform| platform.free_gamepad(global_index));
    }

    fn gamepad_update(&mut self, global_index: i32, state: &GamepadState) {
        self.with(|platform| platform.gamepad_update(global_index, state));
    }

    fn gamepad_touch(&mut self, touch: &GamepadTouch) {
        self.with(|platform| platform.gamepad_touch(touch));
    }

    fn gamepad_motion(&mut self, motion: &GamepadMotion) {
        self.with(|platform| platform.gamepad_motion(motion));
    }

    fn gamepad_battery(&mut self, battery: &GamepadBattery) {
        self.with(|platform| platform.gamepad_battery(battery));
    }

    fn capabilities(&self) -> PlatformCaps {
        self.with(|platform| platform.capabilities())
    }
}

struct StoreInner {
    factory: Mutex<Option<PlatformFactory>>,
    platform: OnceLock<SharedPlatform>,
    mask: SlotMask,
    retained: Mutex<HashMap<String, SharedClient>>,
}

impl StoreInner {
    fn platform(&self) -> SharedPlatform {
        self.platform
            .get_or_init(|| {
                let factory = lock(&self.factory)
                    .take()
                    .expect("the platform factory runs once");
                SharedPlatform::new(factory())
            })
            .clone()
    }

    fn destroy(&self, retained: HashMap<String, SharedClient>) {
        if retained.is_empty() {
            return;
        }
        let Some(mut platform) = self.platform.get().cloned() else {
            return;
        };
        for input in retained.values() {
            client::lock(input).gamepads.destroy_all(&mut platform);
        }
    }
}

impl Drop for StoreInner {
    fn drop(&mut self) {
        let retained = std::mem::take(&mut *lock(&self.retained));
        self.destroy(retained);
    }
}

#[derive(Clone)]
pub struct InputStore {
    inner: Arc<StoreInner>,
}

impl InputStore {
    pub fn new(factory: PlatformFactory) -> Self {
        Self {
            inner: Arc::new(StoreInner {
                factory: Mutex::new(Some(factory)),
                platform: OnceLock::new(),
                mask: SlotMask::default(),
                retained: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn alloc(
        &self,
        session_id: &str,
        config: InputConfig,
        feedback: FeedbackSender,
    ) -> InputHandler {
        let platform = self.inner.platform();
        let (input, resumed) = {
            let mut retained = lock(&self.inner.retained);
            match retained.get(session_id) {
                Some(input) => (Arc::clone(input), true),
                None => {
                    let input = ClientInput::shared(self.inner.mask.clone());
                    retained.insert(session_id.to_owned(), Arc::clone(&input));
                    (input, false)
                }
            }
        };
        let mut handler = InputHandler::retained(Box::new(platform), config, feedback, input);
        if resumed {
            handler.rebind_gamepads();
        }
        handler
    }

    pub fn terminate_gamepads(&self) {
        let retained = std::mem::take(&mut *lock(&self.inner.retained));
        self.inner.destroy(retained);
    }

    pub fn terminate_gamepads_for(&self, session_id: &str) {
        let removed = lock(&self.inner.retained).remove(session_id);
        if let Some(input) = removed {
            self.inner
                .destroy(HashMap::from([(session_id.to_owned(), input)]));
        }
    }

    pub fn retained_sessions(&self) -> usize {
        lock(&self.inner.retained).len()
    }
}
