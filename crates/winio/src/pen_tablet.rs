use std::collections::BTreeSet;
use std::f32::consts::PI;

use meta_deck_platform::{PenInput, TouchPort};
use windows::Win32::UI::Controls::{POINTER_TYPE_INFO, POINTER_TYPE_INFO_0};
use windows::Win32::UI::Input::Pointer::{
    POINTER_FLAG_CANCELED, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE,
    POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_FLAGS, POINTER_PEN_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PEN_FLAG_BARREL, PEN_FLAG_ERASER, PEN_MASK_NONE, PEN_MASK_PRESSURE, PEN_MASK_TILT_X,
    PEN_MASK_TILT_Y, PT_PEN,
};

use crate::display_geometry::{self, Viewport};
use crate::moonlight::{
    LI_PEN_BUTTON_PRIMARY, LI_PEN_BUTTON_SECONDARY, LI_PEN_BUTTON_TERTIARY, LI_ROT_UNKNOWN,
    LI_TILT_UNKNOWN, LI_TOOL_TYPE_ERASER, LI_TOOL_TYPE_PEN, LI_TOUCH_EVENT_CANCEL,
    LI_TOUCH_EVENT_CANCEL_ALL, LI_TOUCH_EVENT_DOWN, LI_TOUCH_EVENT_HOVER_LEAVE,
    LI_TOUCH_EVENT_MOVE, LI_TOUCH_EVENT_UP,
};
use crate::pointer_transition::PointerTransition;
use crate::synthetic_pointer::{
    Injector, PointerDevice, PointerState, clear_flags, has_flags, set_flags,
};

const PRESSURE_SCALE: f32 = 1024.0;
const PEN_CONTACTS: u32 = 1;
const EDGE_TRIGGERED_FLAGS: POINTER_FLAGS = POINTER_FLAGS(
    POINTER_FLAG_DOWN.0 | POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0 | POINTER_FLAG_UPDATE.0,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PenToolType {
    Pen,
    Eraser,
    Unchanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PenButton {
    Primary,
    Secondary,
    Tertiary,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PenToolState {
    pub tool: PenToolType,
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub transition: PointerTransition,
    pub viewport: Viewport,
}

#[derive(Clone, Copy)]
struct StoredPen(POINTER_PEN_INFO);

unsafe impl Send for StoredPen {}

pub struct PenState {
    pointer: StoredPen,
    barrel_pressed: bool,
    active: bool,
    contacting: bool,
}

impl Default for PenState {
    fn default() -> Self {
        let mut pointer = POINTER_PEN_INFO::default();
        pointer.pointerInfo.pointerType = PT_PEN;
        pointer.pointerInfo.pointerId = 0;
        Self {
            pointer: StoredPen(pointer),
            barrel_pressed: false,
            active: false,
            contacting: false,
        }
    }
}

impl PenState {
    pub fn pen_info(&self) -> POINTER_PEN_INFO {
        self.pointer.0
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    fn frame(&self) -> [POINTER_TYPE_INFO; 1] {
        [POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: POINTER_TYPE_INFO_0 {
                penInfo: self.pointer.0,
            },
        }]
    }

    pub fn place_tool(&mut self, state: &PenToolState, inject: &mut Injector<'_>) {
        let pen_info = &mut self.pointer.0;
        match state.tool {
            PenToolType::Eraser => pen_info.penFlags |= PEN_FLAG_ERASER,
            PenToolType::Unchanged => {}
            PenToolType::Pen => pen_info.penFlags &= !PEN_FLAG_ERASER,
        }
        let pointer_info = &mut pen_info.pointerInfo;
        pointer_info.pointerType = PT_PEN;
        pointer_info.pointerId = 0;
        if state.transition == PointerTransition::Update {
            set_flags(
                &mut pointer_info.pointerFlags,
                POINTER_FLAGS(POINTER_FLAG_INRANGE.0 | POINTER_FLAG_UPDATE.0),
            );
            if state.pressure >= 0.0 {
                set_flags(&mut pointer_info.pointerFlags, POINTER_FLAG_INCONTACT);
                if !self.contacting {
                    set_flags(&mut pointer_info.pointerFlags, POINTER_FLAG_DOWN);
                }
            } else {
                clear_flags(&mut pointer_info.pointerFlags, POINTER_FLAG_INCONTACT);
            }
            self.active = true;
            self.contacting = state.pressure >= 0.0;
            let (pixel_x, pixel_y) =
                display_geometry::pointer_location(&state.viewport, state.x, state.y);
            pointer_info.ptPixelLocation.x = pixel_x;
            pointer_info.ptPixelLocation.y = pixel_y;
        } else {
            clear_flags(
                &mut pointer_info.pointerFlags,
                POINTER_FLAGS(POINTER_FLAG_INCONTACT.0 | POINTER_FLAG_INRANGE.0),
            );
            let up_or_update = if self.contacting {
                POINTER_FLAG_UP
            } else {
                POINTER_FLAG_UPDATE
            };
            match state.transition {
                PointerTransition::Cancel => {
                    set_flags(&mut pointer_info.pointerFlags, POINTER_FLAG_CANCELED);
                    set_flags(&mut pointer_info.pointerFlags, up_or_update);
                }
                PointerTransition::Leave => {
                    set_flags(&mut pointer_info.pointerFlags, POINTER_FLAG_UPDATE);
                }
                PointerTransition::Update | PointerTransition::Release => {
                    set_flags(&mut pointer_info.pointerFlags, up_or_update);
                }
            }
            self.active = false;
            self.contacting = false;
        }

        pen_info.penMask = PEN_MASK_NONE;
        if state.pressure > 0.0 {
            pen_info.penMask |= PEN_MASK_PRESSURE;
            pen_info.pressure = (state.pressure.clamp(0.0, 1.0) * PRESSURE_SCALE).round() as u32;
        } else {
            pen_info.pressure = 0;
        }
        if state.tilt_x != 0.0 || state.tilt_y != 0.0 {
            pen_info.penMask |= PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
            pen_info.tiltX = state.tilt_x.clamp(-90.0, 90.0).round() as i32;
            pen_info.tiltY = state.tilt_y.clamp(-90.0, 90.0).round() as i32;
        } else {
            pen_info.tiltX = 0;
            pen_info.tiltY = 0;
        }
        if self.barrel_pressed {
            pen_info.penFlags |= PEN_FLAG_BARREL;
        } else {
            pen_info.penFlags &= !PEN_FLAG_BARREL;
        }

        let frame = self.frame();
        if inject(&frame) {
            clear_flags(
                &mut self.pointer.0.pointerInfo.pointerFlags,
                EDGE_TRIGGERED_FLAGS,
            );
        }
    }

    pub fn button(&mut self, pressed: bool, inject: &mut Injector<'_>) {
        self.barrel_pressed = pressed;
        if self.barrel_pressed {
            self.pointer.0.penFlags |= PEN_FLAG_BARREL;
        } else {
            self.pointer.0.penFlags &= !PEN_FLAG_BARREL;
        }
        if self.active {
            set_flags(
                &mut self.pointer.0.pointerInfo.pointerFlags,
                POINTER_FLAG_UPDATE,
            );
            let frame = self.frame();
            inject(&frame);
            clear_flags(
                &mut self.pointer.0.pointerInfo.pointerFlags,
                EDGE_TRIGGERED_FLAGS,
            );
        }
    }

    pub fn flags(&self) -> POINTER_FLAGS {
        self.pointer.0.pointerInfo.pointerFlags
    }

    pub fn is_contacting(&self) -> bool {
        has_flags(self.flags(), POINTER_FLAG_INCONTACT)
    }
}

impl PointerState for PenState {
    fn repeat_frame(&self) -> Option<Vec<POINTER_TYPE_INFO>> {
        if !self.active {
            return None;
        }
        Some(self.frame().to_vec())
    }
}

pub fn pen_tilt_degrees(rotation: u16, tilt: u8) -> (f32, f32) {
    if tilt == LI_TILT_UNKNOWN || rotation == LI_ROT_UNKNOWN {
        return (0.0, 0.0);
    }
    let rotation_rads = f32::from(rotation) * PI / 180.0;
    let tilt_rads = f32::from(tilt) * PI / 180.0;
    let radius = tilt_rads.sin();
    let z = tilt_rads.cos();
    let tilt_x = ((-rotation_rads).sin() * radius).atan2(z) * 180.0 / PI;
    let tilt_y = ((-rotation_rads).cos() * radius).atan2(z) * 180.0 / PI;
    (tilt_x, tilt_y)
}

pub fn pen_tool_type(tool: u8) -> PenToolType {
    match tool {
        LI_TOOL_TYPE_PEN => PenToolType::Pen,
        LI_TOOL_TYPE_ERASER => PenToolType::Eraser,
        _ => PenToolType::Unchanged,
    }
}

pub fn pen_transition(event_type: u8) -> PointerTransition {
    match event_type {
        LI_TOUCH_EVENT_CANCEL | LI_TOUCH_EVENT_CANCEL_ALL => PointerTransition::Cancel,
        LI_TOUCH_EVENT_UP => PointerTransition::Release,
        LI_TOUCH_EVENT_HOVER_LEAVE => PointerTransition::Leave,
        _ => PointerTransition::Update,
    }
}

pub fn tool_state_from_input(touch_port: &TouchPort, pen: &PenInput) -> PenToolState {
    let transition = pen_transition(pen.event_type);
    let mut rotation = pen.rotation;
    if rotation != LI_ROT_UNKNOWN {
        rotation %= 360;
    }
    let (tilt_x, tilt_y) = if pen.tilt != LI_TILT_UNKNOWN && rotation != LI_ROT_UNKNOWN {
        pen_tilt_degrees(rotation, pen.tilt)
    } else {
        (0.0, 0.0)
    };
    let is_touching = transition == PointerTransition::Update
        && (pen.event_type == LI_TOUCH_EVENT_DOWN || pen.event_type == LI_TOUCH_EVENT_MOVE);
    PenToolState {
        tool: pen_tool_type(pen.tool_type),
        x: pen.x.clamp(0.0, 1.0),
        y: pen.y.clamp(0.0, 1.0),
        pressure: if is_touching {
            pen.pressure_or_distance.clamp(0.0, 1.0)
        } else {
            -1.0
        },
        tilt_x,
        tilt_y,
        transition,
        viewport: display_geometry::pointer_viewport(touch_port),
    }
}

pub fn pressed_buttons(pen_buttons: u8) -> [(PenButton, bool); 3] {
    [
        (PenButton::Primary, pen_buttons & LI_PEN_BUTTON_PRIMARY != 0),
        (
            PenButton::Secondary,
            pen_buttons & LI_PEN_BUTTON_SECONDARY != 0,
        ),
        (
            PenButton::Tertiary,
            pen_buttons & LI_PEN_BUTTON_TERTIARY != 0,
        ),
    ]
}

pub fn apply_pen_input(
    state: &mut PenState,
    pressed_pen_buttons: &mut BTreeSet<PenButton>,
    touch_port: &TouchPort,
    pen: &PenInput,
    inject: &mut Injector<'_>,
) {
    for (button, pressed) in pressed_buttons(pen.pen_buttons) {
        if pressed == pressed_pen_buttons.contains(&button) {
            continue;
        }
        state.button(pressed, inject);
        if pressed {
            pressed_pen_buttons.insert(button);
        } else {
            pressed_pen_buttons.remove(&button);
        }
    }

    if pen.event_type == LI_TOUCH_EVENT_CANCEL_ALL {
        for _button in std::mem::take(pressed_pen_buttons) {
            state.button(false, inject);
        }
    }

    let tool_state = tool_state_from_input(touch_port, pen);
    state.place_tool(&tool_state, inject);
}

pub struct PenTablet {
    device: PointerDevice<PenState>,
    pressed_buttons: BTreeSet<PenButton>,
}

impl PenTablet {
    pub fn create() -> Result<Self, windows::core::Error> {
        let device =
            PointerDevice::create(PT_PEN, PEN_CONTACTS, PenState::default(), "pen tablet")?;
        Ok(Self {
            device,
            pressed_buttons: BTreeSet::new(),
        })
    }

    pub fn update(&mut self, touch_port: &TouchPort, pen: &PenInput) {
        let pressed_buttons = &mut self.pressed_buttons;
        self.device.with(|state, inject| {
            apply_pen_input(state, pressed_buttons, touch_port, pen, inject);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACTIVE: u32 = POINTER_FLAG_INRANGE.0 | POINTER_FLAG_UPDATE.0;

    struct Recorder {
        frames: Vec<(u32, POINTER_PEN_INFO)>,
    }

    impl Recorder {
        fn new() -> Self {
            Self { frames: Vec::new() }
        }

        fn injector(&mut self) -> impl FnMut(&[POINTER_TYPE_INFO]) -> bool + '_ {
            move |frame: &[POINTER_TYPE_INFO]| {
                assert_eq!(frame.len(), 1);
                let pen = unsafe { frame[0].Anonymous.penInfo };
                self.frames.push((pen.pointerInfo.pointerFlags.0, pen));
                true
            }
        }
    }

    fn viewport() -> Viewport {
        Viewport {
            offset_x: 10,
            offset_y: 20,
            width: 200,
            height: 100,
        }
    }

    fn tool(transition: PointerTransition, pressure: f32) -> PenToolState {
        PenToolState {
            tool: PenToolType::Pen,
            x: 0.5,
            y: 0.5,
            pressure,
            tilt_x: 0.0,
            tilt_y: 0.0,
            transition,
            viewport: viewport(),
        }
    }

    #[test]
    fn hover_then_contact_then_release() {
        let mut state = PenState::default();
        let mut recorder = Recorder::new();
        state.place_tool(
            &tool(PointerTransition::Update, -1.0),
            &mut recorder.injector(),
        );
        assert_eq!(recorder.frames[0].0, ACTIVE);
        assert_eq!(recorder.frames[0].1.pointerInfo.ptPixelLocation.x, 110);
        assert_eq!(recorder.frames[0].1.pointerInfo.ptPixelLocation.y, 70);
        assert!(state.is_active());

        state.place_tool(
            &tool(PointerTransition::Update, 0.5),
            &mut recorder.injector(),
        );
        assert_eq!(
            recorder.frames[1].0,
            ACTIVE | POINTER_FLAG_INCONTACT.0 | POINTER_FLAG_DOWN.0
        );
        assert_eq!(recorder.frames[1].1.pressure, 512);
        assert_eq!(recorder.frames[1].1.penMask, PEN_MASK_PRESSURE);

        state.place_tool(
            &tool(PointerTransition::Update, 0.5),
            &mut recorder.injector(),
        );
        assert_eq!(recorder.frames[2].0, ACTIVE | POINTER_FLAG_INCONTACT.0);

        state.place_tool(
            &tool(PointerTransition::Release, -1.0),
            &mut recorder.injector(),
        );
        assert_eq!(recorder.frames[3].0, POINTER_FLAG_UP.0);
        assert!(!state.is_active());
    }

    #[test]
    fn release_while_hovering_is_an_update_and_leave_is_a_bare_update() {
        let mut state = PenState::default();
        let mut recorder = Recorder::new();
        state.place_tool(
            &tool(PointerTransition::Update, -1.0),
            &mut recorder.injector(),
        );
        state.place_tool(
            &tool(PointerTransition::Release, -1.0),
            &mut recorder.injector(),
        );
        assert_eq!(recorder.frames[1].0, POINTER_FLAG_UPDATE.0);
        state.place_tool(
            &tool(PointerTransition::Update, 0.5),
            &mut recorder.injector(),
        );
        state.place_tool(
            &tool(PointerTransition::Leave, -1.0),
            &mut recorder.injector(),
        );
        assert_eq!(recorder.frames[3].0, POINTER_FLAG_UPDATE.0);
    }

    #[test]
    fn cancel_while_contacting_is_up_with_canceled() {
        let mut state = PenState::default();
        let mut recorder = Recorder::new();
        state.place_tool(
            &tool(PointerTransition::Update, 0.5),
            &mut recorder.injector(),
        );
        state.place_tool(
            &tool(PointerTransition::Cancel, -1.0),
            &mut recorder.injector(),
        );
        assert_eq!(
            recorder.frames[1].0,
            POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0
        );
    }

    #[test]
    fn leaving_keeps_the_last_pixel_location() {
        let mut state = PenState::default();
        let mut recorder = Recorder::new();
        state.place_tool(
            &tool(PointerTransition::Update, 0.5),
            &mut recorder.injector(),
        );
        let mut leave = tool(PointerTransition::Leave, -1.0);
        leave.x = 0.0;
        state.place_tool(&leave, &mut recorder.injector());
        assert_eq!(recorder.frames[1].1.pointerInfo.ptPixelLocation.x, 110);
    }

    #[test]
    fn eraser_sets_the_flag_pen_clears_it_and_unchanged_keeps_it() {
        let mut state = PenState::default();
        let mut recorder = Recorder::new();
        let mut eraser = tool(PointerTransition::Update, -1.0);
        eraser.tool = PenToolType::Eraser;
        state.place_tool(&eraser, &mut recorder.injector());
        assert_eq!(state.pen_info().penFlags & PEN_FLAG_ERASER, PEN_FLAG_ERASER);
        let mut unchanged = tool(PointerTransition::Update, -1.0);
        unchanged.tool = PenToolType::Unchanged;
        state.place_tool(&unchanged, &mut recorder.injector());
        assert_eq!(state.pen_info().penFlags & PEN_FLAG_ERASER, PEN_FLAG_ERASER);
        state.place_tool(
            &tool(PointerTransition::Update, -1.0),
            &mut recorder.injector(),
        );
        assert_eq!(state.pen_info().penFlags & PEN_FLAG_ERASER, 0);
    }

    #[test]
    fn tilt_is_clamped_rounded_and_masked() {
        let mut state = PenState::default();
        let mut recorder = Recorder::new();
        let mut tilted = tool(PointerTransition::Update, 0.5);
        tilted.tilt_x = 45.4;
        tilted.tilt_y = -120.0;
        state.place_tool(&tilted, &mut recorder.injector());
        let info = state.pen_info();
        assert_eq!((info.tiltX, info.tiltY), (45, -90));
        assert_eq!(
            info.penMask,
            PEN_MASK_PRESSURE | PEN_MASK_TILT_X | PEN_MASK_TILT_Y
        );
        state.place_tool(
            &tool(PointerTransition::Update, 0.5),
            &mut recorder.injector(),
        );
        let info = state.pen_info();
        assert_eq!((info.tiltX, info.tiltY), (0, 0));
        assert_eq!(info.penMask, PEN_MASK_PRESSURE);
    }

    #[test]
    fn any_button_sets_the_barrel_flag_and_updates_an_active_pen() {
        let mut state = PenState::default();
        let mut recorder = Recorder::new();
        state.button(true, &mut recorder.injector());
        assert!(recorder.frames.is_empty());
        assert_eq!(state.pen_info().penFlags & PEN_FLAG_BARREL, PEN_FLAG_BARREL);
        state.place_tool(
            &tool(PointerTransition::Update, -1.0),
            &mut recorder.injector(),
        );
        assert_eq!(state.pen_info().penFlags & PEN_FLAG_BARREL, PEN_FLAG_BARREL);
        state.button(false, &mut recorder.injector());
        assert_eq!(recorder.frames.len(), 2);
        assert_eq!(
            recorder.frames[1].0,
            POINTER_FLAG_UPDATE.0 | POINTER_FLAG_INRANGE.0
        );
        assert_eq!(state.pen_info().penFlags & PEN_FLAG_BARREL, 0);
    }

    #[test]
    fn repeat_frame_only_exists_while_active() {
        let mut state = PenState::default();
        let mut recorder = Recorder::new();
        assert!(state.repeat_frame().is_none());
        state.place_tool(
            &tool(PointerTransition::Update, -1.0),
            &mut recorder.injector(),
        );
        assert_eq!(state.repeat_frame().expect("frame").len(), 1);
        state.place_tool(
            &tool(PointerTransition::Leave, -1.0),
            &mut recorder.injector(),
        );
        assert!(state.repeat_frame().is_none());
    }

    #[test]
    fn tilt_formula_matches_the_reference() {
        assert_eq!(pen_tilt_degrees(LI_ROT_UNKNOWN, 30), (0.0, 0.0));
        assert_eq!(pen_tilt_degrees(0, LI_TILT_UNKNOWN), (0.0, 0.0));
        let (x, y) = pen_tilt_degrees(0, 45);
        assert!(x.abs() < 1e-4 && (y - 45.0).abs() < 1e-3);
        let (x, y) = pen_tilt_degrees(90, 45);
        assert!((x + 45.0).abs() < 1e-3 && y.abs() < 1e-3);
        let (x, y) = pen_tilt_degrees(180, 45);
        assert!(x.abs() < 1e-3 && (y + 45.0).abs() < 1e-3);
        let (x, y) = pen_tilt_degrees(270, 45);
        assert!((x - 45.0).abs() < 1e-3 && y.abs() < 1e-3);
    }

    fn pen_input(event_type: u8) -> PenInput {
        PenInput {
            event_type,
            tool_type: LI_TOOL_TYPE_PEN,
            pen_buttons: 0,
            tilt: LI_TILT_UNKNOWN,
            rotation: LI_ROT_UNKNOWN,
            x: 0.5,
            y: 0.5,
            pressure_or_distance: 0.75,
            contact_area_major: 0.0,
            contact_area_minor: 0.0,
        }
    }

    fn touch_port() -> TouchPort {
        TouchPort {
            offset_x: 10,
            offset_y: 20,
            width: 200,
            height: 100,
            logical_width: 200,
            logical_height: 100,
            env_offset_x: 0,
            env_offset_y: 0,
        }
    }

    #[test]
    fn event_types_map_to_transitions() {
        assert_eq!(
            pen_transition(LI_TOUCH_EVENT_CANCEL),
            PointerTransition::Cancel
        );
        assert_eq!(
            pen_transition(LI_TOUCH_EVENT_CANCEL_ALL),
            PointerTransition::Cancel
        );
        assert_eq!(
            pen_transition(LI_TOUCH_EVENT_UP),
            PointerTransition::Release
        );
        assert_eq!(
            pen_transition(LI_TOUCH_EVENT_HOVER_LEAVE),
            PointerTransition::Leave
        );
        assert_eq!(
            pen_transition(LI_TOUCH_EVENT_DOWN),
            PointerTransition::Update
        );
        assert_eq!(pen_transition(0x05), PointerTransition::Update);
    }

    #[test]
    fn tool_types_map_with_unknown_left_unchanged() {
        assert_eq!(pen_tool_type(LI_TOOL_TYPE_PEN), PenToolType::Pen);
        assert_eq!(pen_tool_type(LI_TOOL_TYPE_ERASER), PenToolType::Eraser);
        assert_eq!(pen_tool_type(0), PenToolType::Unchanged);
        assert_eq!(pen_tool_type(9), PenToolType::Unchanged);
    }

    #[test]
    fn tool_state_uses_pressure_only_for_down_and_move() {
        let port = touch_port();
        assert_eq!(
            tool_state_from_input(&port, &pen_input(LI_TOUCH_EVENT_DOWN)).pressure,
            0.75
        );
        assert_eq!(
            tool_state_from_input(&port, &pen_input(LI_TOUCH_EVENT_MOVE)).pressure,
            0.75
        );
        assert_eq!(tool_state_from_input(&port, &pen_input(0)).pressure, -1.0);
        assert_eq!(
            tool_state_from_input(&port, &pen_input(0x05)).pressure,
            -1.0
        );
        assert_eq!(
            tool_state_from_input(&port, &pen_input(LI_TOUCH_EVENT_UP)).pressure,
            -1.0
        );
    }

    #[test]
    fn tool_state_tilt_needs_known_rotation_and_tilt_and_wraps_rotation() {
        let port = touch_port();
        let mut input = pen_input(LI_TOUCH_EVENT_MOVE);
        input.tilt = 45;
        assert_eq!(
            (
                tool_state_from_input(&port, &input).tilt_x,
                tool_state_from_input(&port, &input).tilt_y
            ),
            (0.0, 0.0)
        );
        input.rotation = 450;
        let state = tool_state_from_input(&port, &input);
        assert!((state.tilt_x + 45.0).abs() < 1e-3);
        assert!(state.tilt_y.abs() < 1e-3);
    }

    #[test]
    fn tool_state_clamps_position_and_uses_the_port_viewport() {
        let mut input = pen_input(LI_TOUCH_EVENT_MOVE);
        input.x = 2.0;
        input.y = -1.0;
        let state = tool_state_from_input(&touch_port(), &input);
        assert_eq!((state.x, state.y), (1.0, 0.0));
        assert_eq!(state.viewport.offset_x, 10);
        assert_eq!(state.viewport.width, 200);
    }

    #[test]
    fn dispatcher_tracks_button_changes_and_releases_them_on_cancel_all() {
        let mut state = PenState::default();
        let mut pressed = BTreeSet::new();
        let mut recorder = Recorder::new();
        let port = touch_port();
        let mut down = pen_input(LI_TOUCH_EVENT_DOWN);
        down.pen_buttons = LI_PEN_BUTTON_PRIMARY | LI_PEN_BUTTON_TERTIARY;
        apply_pen_input(
            &mut state,
            &mut pressed,
            &port,
            &down,
            &mut recorder.injector(),
        );
        assert_eq!(pressed.len(), 2);
        assert_eq!(state.pen_info().penFlags & PEN_FLAG_BARREL, PEN_FLAG_BARREL);

        let mut released = pen_input(LI_TOUCH_EVENT_MOVE);
        released.pen_buttons = LI_PEN_BUTTON_TERTIARY;
        apply_pen_input(
            &mut state,
            &mut pressed,
            &port,
            &released,
            &mut recorder.injector(),
        );
        assert_eq!(
            pressed.iter().copied().collect::<Vec<_>>(),
            vec![PenButton::Tertiary]
        );
        assert_eq!(state.pen_info().penFlags & PEN_FLAG_BARREL, 0);

        let mut cancel_all = pen_input(LI_TOUCH_EVENT_CANCEL_ALL);
        cancel_all.pen_buttons = LI_PEN_BUTTON_TERTIARY;
        apply_pen_input(
            &mut state,
            &mut pressed,
            &port,
            &cancel_all,
            &mut recorder.injector(),
        );
        assert!(pressed.is_empty());
        assert!(!state.is_active());
    }

    #[test]
    fn button_only_event_places_a_hover_without_pressure() {
        let mut state = PenState::default();
        let mut pressed = BTreeSet::new();
        let mut recorder = Recorder::new();
        let port = touch_port();
        apply_pen_input(
            &mut state,
            &mut pressed,
            &port,
            &pen_input(LI_TOUCH_EVENT_DOWN),
            &mut recorder.injector(),
        );
        assert!(state.is_contacting() || state.is_active());
        apply_pen_input(
            &mut state,
            &mut pressed,
            &port,
            &pen_input(0x05),
            &mut recorder.injector(),
        );
        assert!(!state.is_contacting());
        assert!(state.is_active());
    }
}
