use std::collections::BTreeSet;
use std::f32::consts::PI;

use meta_deck_platform::{TouchInput, TouchPort};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::Controls::{POINTER_TYPE_INFO, POINTER_TYPE_INFO_0};
use windows::Win32::UI::Input::Pointer::{
    POINTER_FLAG_CANCELED, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE,
    POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_FLAGS, POINTER_TOUCH_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PT_TOUCH, TOUCH_MASK_CONTACTAREA, TOUCH_MASK_NONE, TOUCH_MASK_ORIENTATION, TOUCH_MASK_PRESSURE,
};

use crate::display_geometry::{self, Viewport};
use crate::moonlight::{
    LI_ROT_UNKNOWN, LI_TOUCH_EVENT_CANCEL, LI_TOUCH_EVENT_CANCEL_ALL, LI_TOUCH_EVENT_DOWN,
    LI_TOUCH_EVENT_HOVER, LI_TOUCH_EVENT_HOVER_LEAVE, LI_TOUCH_EVENT_MOVE, LI_TOUCH_EVENT_UP,
};
use crate::pointer_transition::PointerTransition;
use crate::synthetic_pointer::{Injector, PointerDevice, PointerState, clear_flags, set_flags};

pub const MAX_CONTACTS: usize = 10;
const PRESSURE_SCALE: f32 = 1024.0;
const DEFAULT_PRESSURE: u32 = 512;
const EDGE_TRIGGERED_FLAGS: POINTER_FLAGS = POINTER_FLAGS(
    POINTER_FLAG_DOWN.0 | POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0 | POINTER_FLAG_UPDATE.0,
);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TouchContact {
    pub id: i32,
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub orientation: i32,
    pub touching: bool,
    pub viewport: Viewport,
    pub contact_major_axis: f32,
    pub contact_minor_axis: f32,
}

#[derive(Clone, Copy, Default)]
struct StoredTouch(POINTER_TOUCH_INFO);

unsafe impl Send for StoredTouch {}

impl StoredTouch {
    fn type_info(&self) -> POINTER_TYPE_INFO {
        POINTER_TYPE_INFO {
            r#type: PT_TOUCH,
            Anonymous: POINTER_TYPE_INFO_0 { touchInfo: self.0 },
        }
    }
}

#[derive(Default)]
pub struct TouchState {
    contacts: [StoredTouch; MAX_CONTACTS],
    contact_ids: [Option<i32>; MAX_CONTACTS],
    contact_touching: [bool; MAX_CONTACTS],
    active_contacts: usize,
}

fn update_contact_area(touch_info: &mut POINTER_TOUCH_INFO, contact: &TouchContact) {
    if contact.contact_major_axis <= 0.0 || contact.contact_minor_axis <= 0.0 {
        touch_info.rcContact = RECT::default();
        return;
    }
    let rotation = contact.orientation as f32 * PI / 180.0;
    let minor_rotation = rotation + PI / 2.0;
    let width = (rotation.cos() * contact.contact_major_axis).abs()
        + (minor_rotation.cos() * contact.contact_minor_axis).abs();
    let height = (rotation.sin() * contact.contact_major_axis).abs()
        + (minor_rotation.sin() * contact.contact_minor_axis).abs();
    let location = touch_info.pointerInfo.ptPixelLocation;
    touch_info.rcContact.left = location.x - (width / 2.0).floor() as i32;
    touch_info.rcContact.right = location.x + (width / 2.0).ceil() as i32;
    touch_info.rcContact.top = location.y - (height / 2.0).floor() as i32;
    touch_info.rcContact.bottom = location.y + (height / 2.0).ceil() as i32;
    touch_info.touchMask |= TOUCH_MASK_CONTACTAREA;
}

impl TouchState {
    pub fn active_contacts(&self) -> usize {
        self.active_contacts
    }

    fn find_contact_slot(&self, contact_id: i32) -> Option<usize> {
        (0..self.active_contacts).find(|index| self.contact_ids[*index] == Some(contact_id))
    }

    fn slot_for_contact(&mut self, contact_id: i32) -> Option<usize> {
        if let Some(slot) = self.find_contact_slot(contact_id) {
            return Some(slot);
        }
        if self.active_contacts >= MAX_CONTACTS {
            return None;
        }
        let slot = self.active_contacts;
        self.active_contacts += 1;
        self.contact_ids[slot] = Some(contact_id);
        Some(slot)
    }

    fn erase_slot(&mut self, slot: usize) {
        for index in slot..self.active_contacts.saturating_sub(1) {
            self.contacts[index] = self.contacts[index + 1];
            self.contact_ids[index] = self.contact_ids[index + 1];
            self.contact_touching[index] = self.contact_touching[index + 1];
        }
        let last = self.active_contacts - 1;
        self.contacts[last] = StoredTouch::default();
        self.contact_ids[last] = None;
        self.contact_touching[last] = false;
        self.active_contacts -= 1;
    }

    pub fn frame(&self) -> Vec<POINTER_TYPE_INFO> {
        self.contacts[..self.active_contacts]
            .iter()
            .map(StoredTouch::type_info)
            .collect()
    }

    pub fn place_contact(
        &mut self,
        contact: &TouchContact,
        inject: &mut Injector<'_>,
    ) -> Result<(), String> {
        if contact.id < 0 {
            return Err(String::from(
                "Windows touch contact id must not be negative",
            ));
        }
        let Some(slot) = self.slot_for_contact(contact.id) else {
            return Err(String::from("too many active Windows touch contacts"));
        };

        let was_touching = self.contact_touching[slot];
        let touch_info = &mut self.contacts[slot].0;
        let pointer_info = &mut touch_info.pointerInfo;
        pointer_info.pointerType = PT_TOUCH;
        pointer_info.pointerId = contact.id as u32;
        set_flags(&mut pointer_info.pointerFlags, POINTER_FLAG_INRANGE);
        if contact.touching {
            set_flags(&mut pointer_info.pointerFlags, POINTER_FLAG_INCONTACT);
            set_flags(
                &mut pointer_info.pointerFlags,
                if was_touching {
                    POINTER_FLAG_UPDATE
                } else {
                    POINTER_FLAG_DOWN
                },
            );
        } else {
            clear_flags(&mut pointer_info.pointerFlags, POINTER_FLAG_INCONTACT);
            set_flags(&mut pointer_info.pointerFlags, POINTER_FLAG_UPDATE);
        }
        let (pixel_x, pixel_y) =
            display_geometry::pointer_location(&contact.viewport, contact.x, contact.y);
        pointer_info.ptPixelLocation.x = pixel_x;
        pointer_info.ptPixelLocation.y = pixel_y;

        touch_info.touchMask = TOUCH_MASK_NONE;
        if contact.touching && contact.pressure > 0.0 {
            touch_info.touchMask |= TOUCH_MASK_PRESSURE;
            touch_info.pressure =
                (contact.pressure.clamp(0.0, 1.0) * PRESSURE_SCALE).round() as u32;
        } else if contact.touching {
            touch_info.pressure = DEFAULT_PRESSURE;
        } else {
            touch_info.pressure = 0;
            touch_info.rcContact = RECT::default();
        }
        if contact.orientation != 0 {
            touch_info.touchMask |= TOUCH_MASK_ORIENTATION;
            touch_info.orientation = ((contact.orientation % 360 + 360) % 360) as u32;
        } else {
            touch_info.orientation = 0;
        }
        if contact.touching {
            update_contact_area(touch_info, contact);
        }

        let frame = self.frame();
        if inject(&frame) {
            let touch_info = &mut self.contacts[slot].0;
            clear_flags(
                &mut touch_info.pointerInfo.pointerFlags,
                EDGE_TRIGGERED_FLAGS,
            );
            self.contact_touching[slot] = contact.touching;
        }
        Ok(())
    }

    pub fn release_contact(
        &mut self,
        contact_id: i32,
        transition: PointerTransition,
        inject: &mut Injector<'_>,
    ) {
        let Some(slot) = self.find_contact_slot(contact_id) else {
            return;
        };
        let was_touching = self.contact_touching[slot];
        let flags = &mut self.contacts[slot].0.pointerInfo.pointerFlags;
        clear_flags(
            flags,
            POINTER_FLAGS(POINTER_FLAG_INCONTACT.0 | POINTER_FLAG_INRANGE.0),
        );
        let up_or_update = if was_touching {
            POINTER_FLAG_UP
        } else {
            POINTER_FLAG_UPDATE
        };
        match transition {
            PointerTransition::Cancel => {
                set_flags(flags, POINTER_FLAG_CANCELED);
                set_flags(flags, up_or_update);
            }
            PointerTransition::Leave => set_flags(flags, POINTER_FLAG_UPDATE),
            PointerTransition::Update | PointerTransition::Release => {
                set_flags(flags, up_or_update);
            }
        }
        let frame = self.frame();
        if inject(&frame) {
            self.erase_slot(slot);
        }
    }

    pub fn contact_flags(&self, contact_id: i32) -> Option<POINTER_FLAGS> {
        let slot = self.find_contact_slot(contact_id)?;
        Some(self.contacts[slot].0.pointerInfo.pointerFlags)
    }

    pub fn contact(&self, contact_id: i32) -> Option<POINTER_TOUCH_INFO> {
        let slot = self.find_contact_slot(contact_id)?;
        Some(self.contacts[slot].0)
    }
}

impl PointerState for TouchState {
    fn repeat_frame(&self) -> Option<Vec<POINTER_TYPE_INFO>> {
        if self.active_contacts == 0 {
            return None;
        }
        Some(self.frame())
    }
}

pub fn touch_orientation(rotation: u16) -> i32 {
    if rotation == LI_ROT_UNKNOWN {
        return 0;
    }
    let mut adjusted = i32::from(rotation);
    if adjusted > 90 && adjusted < 270 {
        adjusted = 180 - adjusted;
    }
    if adjusted > 90 {
        adjusted -= 360;
    } else if adjusted < -90 {
        adjusted += 360;
    }
    adjusted
}

pub fn contact_from_input(touch_port: &TouchPort, touch: &TouchInput) -> TouchContact {
    TouchContact {
        id: touch.pointer_id as i32,
        x: touch.x.clamp(0.0, 1.0),
        y: touch.y.clamp(0.0, 1.0),
        pressure: touch.pressure_or_distance.clamp(0.0, 1.0),
        orientation: touch_orientation(touch.rotation),
        touching: touch.event_type != LI_TOUCH_EVENT_HOVER,
        viewport: display_geometry::pointer_viewport(touch_port),
        contact_major_axis: touch.contact_area_major,
        contact_minor_axis: touch.contact_area_minor,
    }
}

pub fn apply_touch_input(
    state: &mut TouchState,
    active_touches: &mut BTreeSet<i32>,
    touch_port: &TouchPort,
    touch: &TouchInput,
    inject: &mut Injector<'_>,
) {
    let pointer_id = touch.pointer_id as i32;
    match touch.event_type {
        LI_TOUCH_EVENT_CANCEL_ALL => {
            for id in std::mem::take(active_touches) {
                state.release_contact(id, PointerTransition::Cancel, inject);
            }
        }
        LI_TOUCH_EVENT_UP => {
            state.release_contact(pointer_id, PointerTransition::Release, inject);
            active_touches.remove(&pointer_id);
        }
        LI_TOUCH_EVENT_CANCEL => {
            state.release_contact(pointer_id, PointerTransition::Cancel, inject);
            active_touches.remove(&pointer_id);
        }
        LI_TOUCH_EVENT_HOVER_LEAVE => {
            state.release_contact(pointer_id, PointerTransition::Leave, inject);
            active_touches.remove(&pointer_id);
        }
        LI_TOUCH_EVENT_HOVER | LI_TOUCH_EVENT_DOWN | LI_TOUCH_EVENT_MOVE => {
            let contact = contact_from_input(touch_port, touch);
            if let Err(message) = state.place_contact(&contact, inject) {
                tracing::warn!("submit Windows touchscreen contact: {}", message);
            }
            active_touches.insert(contact.id);
        }
        _ => {}
    }
}

pub struct Touchscreen {
    device: PointerDevice<TouchState>,
    active_touches: BTreeSet<i32>,
}

impl Touchscreen {
    pub fn create() -> Result<Self, windows::core::Error> {
        let device = PointerDevice::create(
            PT_TOUCH,
            MAX_CONTACTS as u32,
            TouchState::default(),
            "touchscreen",
        )?;
        Ok(Self {
            device,
            active_touches: BTreeSet::new(),
        })
    }

    pub fn update(&mut self, touch_port: &TouchPort, touch: &TouchInput) {
        let active_touches = &mut self.active_touches;
        self.device.with(|state, inject| {
            apply_touch_input(state, active_touches, touch_port, touch, inject);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic_pointer::has_flags;

    const DOWN: u32 = POINTER_FLAG_DOWN.0 | POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0;
    const UPDATE: u32 = POINTER_FLAG_UPDATE.0 | POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0;

    struct Recorder {
        frames: Vec<Vec<(u32, u32)>>,
        succeed: bool,
    }

    impl Recorder {
        fn new() -> Self {
            Self {
                frames: Vec::new(),
                succeed: true,
            }
        }

        fn injector(&mut self) -> impl FnMut(&[POINTER_TYPE_INFO]) -> bool + '_ {
            move |frame: &[POINTER_TYPE_INFO]| {
                let summary = frame
                    .iter()
                    .map(|info| {
                        let touch = unsafe { info.Anonymous.touchInfo };
                        (
                            touch.pointerInfo.pointerId,
                            touch.pointerInfo.pointerFlags.0,
                        )
                    })
                    .collect();
                self.frames.push(summary);
                self.succeed
            }
        }
    }

    fn viewport() -> Viewport {
        Viewport {
            offset_x: 100,
            offset_y: 200,
            width: 1000,
            height: 500,
        }
    }

    fn contact(id: i32, x: f32, y: f32, touching: bool) -> TouchContact {
        TouchContact {
            id,
            x,
            y,
            pressure: 0.5,
            orientation: 0,
            touching,
            viewport: viewport(),
            contact_major_axis: 0.0,
            contact_minor_axis: 0.0,
        }
    }

    #[test]
    fn first_contact_is_down_then_updates() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        state
            .place_contact(&contact(5, 0.5, 0.5, true), &mut recorder.injector())
            .expect("place");
        let info = state.contact(5).expect("tracked");
        assert_eq!(info.pointerInfo.pointerId, 5);
        assert_eq!(info.pointerInfo.ptPixelLocation.x, 600);
        assert_eq!(info.pointerInfo.ptPixelLocation.y, 450);
        assert_eq!(recorder.frames, vec![vec![(5, DOWN)]]);
        assert_eq!(
            state.contact_flags(5).expect("tracked").0,
            DOWN & !EDGE_TRIGGERED_FLAGS.0
        );

        state
            .place_contact(&contact(5, 0.6, 0.5, true), &mut recorder.injector())
            .expect("place");
        assert_eq!(recorder.frames[1], vec![(5, UPDATE)]);
    }

    #[test]
    fn failed_injection_keeps_the_contact_in_the_down_state() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        recorder.succeed = false;
        state
            .place_contact(&contact(1, 0.0, 0.0, true), &mut recorder.injector())
            .expect("place");
        assert_eq!(state.contact_flags(1).expect("tracked").0, DOWN);
        recorder.succeed = true;
        state
            .place_contact(&contact(1, 0.0, 0.0, true), &mut recorder.injector())
            .expect("place");
        assert_eq!(recorder.frames.last().expect("frame"), &vec![(1, DOWN)]);
    }

    #[test]
    fn every_frame_carries_all_active_contacts() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        state
            .place_contact(&contact(1, 0.1, 0.1, true), &mut recorder.injector())
            .expect("place");
        state
            .place_contact(&contact(2, 0.2, 0.2, true), &mut recorder.injector())
            .expect("place");
        assert_eq!(
            recorder.frames[1],
            vec![
                (1, POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0),
                (2, DOWN)
            ]
        );
        assert_eq!(state.repeat_frame().expect("frame").len(), 2);
    }

    #[test]
    fn hover_is_in_range_without_contact_and_clears_the_contact_area() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        state
            .place_contact(&contact(3, 0.5, 0.5, false), &mut recorder.injector())
            .expect("place");
        let info = state.contact(3).expect("tracked");
        assert_eq!(info.pressure, 0);
        assert_eq!(info.touchMask, TOUCH_MASK_NONE);
        assert_eq!(
            recorder.frames[0],
            vec![(3, POINTER_FLAG_INRANGE.0 | POINTER_FLAG_UPDATE.0)]
        );
    }

    #[test]
    fn release_of_a_touching_contact_sends_up_and_frees_the_slot() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        state
            .place_contact(&contact(4, 0.5, 0.5, true), &mut recorder.injector())
            .expect("place");
        state.release_contact(4, PointerTransition::Release, &mut recorder.injector());
        assert_eq!(recorder.frames[1], vec![(4, POINTER_FLAG_UP.0)]);
        assert_eq!(state.active_contacts(), 0);
        assert!(state.repeat_frame().is_none());
    }

    #[test]
    fn cancel_of_a_touching_contact_is_up_with_canceled() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        state
            .place_contact(&contact(4, 0.5, 0.5, true), &mut recorder.injector())
            .expect("place");
        state.release_contact(4, PointerTransition::Cancel, &mut recorder.injector());
        assert_eq!(
            recorder.frames[1],
            vec![(4, POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0)]
        );
    }

    #[test]
    fn release_of_a_hovering_contact_is_an_update_and_leave_is_a_bare_update() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        state
            .place_contact(&contact(6, 0.5, 0.5, false), &mut recorder.injector())
            .expect("place");
        state.release_contact(6, PointerTransition::Release, &mut recorder.injector());
        assert_eq!(recorder.frames[1], vec![(6, POINTER_FLAG_UPDATE.0)]);
        state
            .place_contact(&contact(7, 0.5, 0.5, true), &mut recorder.injector())
            .expect("place");
        state.release_contact(7, PointerTransition::Leave, &mut recorder.injector());
        assert_eq!(
            recorder.frames.last().expect("frame"),
            &vec![(7, POINTER_FLAG_UPDATE.0)]
        );
    }

    #[test]
    fn failed_release_injection_keeps_the_contact() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        state
            .place_contact(&contact(8, 0.5, 0.5, true), &mut recorder.injector())
            .expect("place");
        recorder.succeed = false;
        state.release_contact(8, PointerTransition::Release, &mut recorder.injector());
        assert_eq!(state.active_contacts(), 1);
    }

    #[test]
    fn releasing_an_unknown_contact_does_nothing() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        state.release_contact(99, PointerTransition::Release, &mut recorder.injector());
        assert!(recorder.frames.is_empty());
    }

    #[test]
    fn erasing_a_middle_slot_shifts_the_rest_down() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        for id in 1..=3 {
            state
                .place_contact(&contact(id, 0.5, 0.5, true), &mut recorder.injector())
                .expect("place");
        }
        state.release_contact(2, PointerTransition::Release, &mut recorder.injector());
        let ids: Vec<u32> = state
            .frame()
            .iter()
            .map(|info| unsafe { info.Anonymous.touchInfo }.pointerInfo.pointerId)
            .collect();
        assert_eq!(ids, vec![1, 3]);
    }

    #[test]
    fn the_eleventh_contact_and_negative_ids_are_rejected() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        for id in 0..MAX_CONTACTS as i32 {
            state
                .place_contact(&contact(id, 0.5, 0.5, true), &mut recorder.injector())
                .expect("place");
        }
        assert!(
            state
                .place_contact(&contact(50, 0.5, 0.5, true), &mut recorder.injector())
                .is_err()
        );
        assert!(
            state
                .place_contact(&contact(-1, 0.5, 0.5, true), &mut recorder.injector())
                .is_err()
        );
        assert_eq!(state.active_contacts(), MAX_CONTACTS);
    }

    #[test]
    fn pressure_and_orientation_follow_the_reference_rules() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        let mut pressed = contact(1, 0.5, 0.5, true);
        pressed.pressure = 0.25;
        pressed.orientation = -30;
        state
            .place_contact(&pressed, &mut recorder.injector())
            .expect("place");
        let info = state.contact(1).expect("tracked");
        assert_eq!(info.pressure, 256);
        assert_eq!(info.orientation, 330);
        assert_eq!(info.touchMask, TOUCH_MASK_PRESSURE | TOUCH_MASK_ORIENTATION);

        let mut unknown_pressure = contact(2, 0.5, 0.5, true);
        unknown_pressure.pressure = 0.0;
        state
            .place_contact(&unknown_pressure, &mut recorder.injector())
            .expect("place");
        let info = state.contact(2).expect("tracked");
        assert_eq!(info.pressure, 512);
        assert_eq!(info.touchMask, TOUCH_MASK_NONE);
        assert_eq!(info.orientation, 0);
    }

    #[test]
    fn contact_area_is_the_bounding_box_of_the_ellipse() {
        let mut state = TouchState::default();
        let mut recorder = Recorder::new();
        let mut tall = contact(1, 0.5, 0.5, true);
        tall.contact_major_axis = 60.0;
        tall.contact_minor_axis = 20.0;
        tall.orientation = 0;
        state
            .place_contact(&tall, &mut recorder.injector())
            .expect("place");
        let info = state.contact(1).expect("tracked");
        assert_eq!(
            info.touchMask & TOUCH_MASK_CONTACTAREA,
            TOUCH_MASK_CONTACTAREA
        );
        assert_eq!(info.rcContact.right - info.rcContact.left, 60);
        assert_eq!(info.rcContact.bottom - info.rcContact.top, 20);
        assert_eq!(info.rcContact.left, 600 - 30);
        assert_eq!(info.rcContact.top, 450 - 10);

        let mut missing_minor = contact(2, 0.5, 0.5, true);
        missing_minor.contact_major_axis = 60.0;
        state
            .place_contact(&missing_minor, &mut recorder.injector())
            .expect("place");
        let info = state.contact(2).expect("tracked");
        assert_eq!(info.rcContact, RECT::default());
        assert_eq!(info.touchMask & TOUCH_MASK_CONTACTAREA, 0);
    }

    #[test]
    fn orientation_is_normalised_like_the_reference() {
        assert_eq!(touch_orientation(LI_ROT_UNKNOWN), 0);
        assert_eq!(touch_orientation(0), 0);
        assert_eq!(touch_orientation(45), 45);
        assert_eq!(touch_orientation(90), 90);
        assert_eq!(touch_orientation(135), 45);
        assert_eq!(touch_orientation(180), 0);
        assert_eq!(touch_orientation(225), -45);
        assert_eq!(touch_orientation(270), -90);
        assert_eq!(touch_orientation(300), -60);
        assert_eq!(touch_orientation(359), -1);
    }

    fn touch_input(event_type: u8, pointer_id: u32) -> TouchInput {
        TouchInput {
            event_type,
            rotation: LI_ROT_UNKNOWN,
            pointer_id,
            x: 0.5,
            y: 0.5,
            pressure_or_distance: 1.0,
            contact_area_major: 0.0,
            contact_area_minor: 0.0,
        }
    }

    fn touch_port() -> TouchPort {
        TouchPort {
            offset_x: 100,
            offset_y: 200,
            width: 1000,
            height: 500,
            logical_width: 1000,
            logical_height: 500,
            env_offset_x: 0,
            env_offset_y: 0,
        }
    }

    #[test]
    fn dispatcher_maps_events_to_contact_operations() {
        let mut state = TouchState::default();
        let mut active = BTreeSet::new();
        let mut recorder = Recorder::new();
        let port = touch_port();
        apply_touch_input(
            &mut state,
            &mut active,
            &port,
            &touch_input(LI_TOUCH_EVENT_DOWN, 1),
            &mut recorder.injector(),
        );
        apply_touch_input(
            &mut state,
            &mut active,
            &port,
            &touch_input(LI_TOUCH_EVENT_DOWN, 2),
            &mut recorder.injector(),
        );
        assert_eq!(active.len(), 2);
        apply_touch_input(
            &mut state,
            &mut active,
            &port,
            &touch_input(LI_TOUCH_EVENT_UP, 1),
            &mut recorder.injector(),
        );
        assert_eq!(active.len(), 1);
        apply_touch_input(
            &mut state,
            &mut active,
            &port,
            &touch_input(LI_TOUCH_EVENT_CANCEL_ALL, 0),
            &mut recorder.injector(),
        );
        assert!(active.is_empty());
        assert_eq!(state.active_contacts(), 0);
    }

    #[test]
    fn dispatcher_ignores_button_only_events_and_hovers_without_contact() {
        let mut state = TouchState::default();
        let mut active = BTreeSet::new();
        let mut recorder = Recorder::new();
        let port = touch_port();
        apply_touch_input(
            &mut state,
            &mut active,
            &port,
            &touch_input(0x05, 1),
            &mut recorder.injector(),
        );
        assert!(recorder.frames.is_empty());
        apply_touch_input(
            &mut state,
            &mut active,
            &port,
            &touch_input(LI_TOUCH_EVENT_HOVER, 1),
            &mut recorder.injector(),
        );
        assert!(
            !state
                .contact(1)
                .map(|info| has_flags(info.pointerInfo.pointerFlags, POINTER_FLAG_INCONTACT))
                .expect("tracked")
        );
        apply_touch_input(
            &mut state,
            &mut active,
            &port,
            &touch_input(LI_TOUCH_EVENT_HOVER_LEAVE, 1),
            &mut recorder.injector(),
        );
        assert_eq!(state.active_contacts(), 0);
        assert!(active.is_empty());
    }

    #[test]
    fn contact_from_input_clamps_and_uses_the_touch_port_viewport() {
        let mut input = touch_input(LI_TOUCH_EVENT_MOVE, 7);
        input.x = 1.5;
        input.y = -0.5;
        input.pressure_or_distance = 3.0;
        input.rotation = 135;
        let contact = contact_from_input(&touch_port(), &input);
        assert_eq!(contact.id, 7);
        assert_eq!((contact.x, contact.y, contact.pressure), (1.0, 0.0, 1.0));
        assert_eq!(contact.orientation, 45);
        assert!(contact.touching);
        assert_eq!(contact.viewport.width, 1000);
        let hover = contact_from_input(&touch_port(), &touch_input(LI_TOUCH_EVENT_HOVER, 1));
        assert!(!hover.touching);
    }
}
