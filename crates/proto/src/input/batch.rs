use crate::input::packet::{
    self, ABS_MOUSE_MOVE_SIZE, CONTROLLER_MOTION_SIZE, CONTROLLER_TOUCH_SIZE, LI_TOUCH_EVENT_HOVER,
    LI_TOUCH_EVENT_MOVE, MOUSE_MOVE_ABS_MAGIC, MOUSE_MOVE_REL_MAGIC_GEN5,
    MULTI_CONTROLLER_MAGIC_GEN5, MULTI_CONTROLLER_SIZE, PEN_SIZE, SCROLL_MAGIC_GEN5,
    SS_CONTROLLER_MOTION_MAGIC, SS_CONTROLLER_TOUCH_MAGIC, SS_HSCROLL_MAGIC, SS_PEN_MAGIC,
    SS_TOUCH_MAGIC, TOUCH_SIZE,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchResult {
    Batched,
    NotBatchable,
    TerminateBatch,
}

fn is_move_or_hover(event_type: u8) -> bool {
    event_type == LI_TOUCH_EVENT_MOVE || event_type == LI_TOUCH_EVENT_HOVER
}

fn copy_latest(destination: &mut [u8], source: &[u8], size: usize) -> BatchResult {
    destination[..size].copy_from_slice(&source[..size]);
    BatchResult::Batched
}

fn add_be_i16(destination: &mut [u8], source: &[u8], offset: usize) -> Option<i16> {
    let sum = packet::be_i16(destination, offset).checked_add(packet::be_i16(source, offset))?;
    destination[offset..offset + 2].copy_from_slice(&sum.to_be_bytes());
    Some(sum)
}

fn batch_relative_mouse(destination: &mut [u8], source: &[u8]) -> BatchResult {
    let delta_x = packet::be_i16(destination, 8).checked_add(packet::be_i16(source, 8));
    let delta_y = packet::be_i16(destination, 10).checked_add(packet::be_i16(source, 10));
    match (delta_x, delta_y) {
        (Some(delta_x), Some(delta_y)) => {
            destination[8..10].copy_from_slice(&delta_x.to_be_bytes());
            destination[10..12].copy_from_slice(&delta_y.to_be_bytes());
            BatchResult::Batched
        }
        _ => BatchResult::TerminateBatch,
    }
}

fn batch_absolute_mouse(destination: &mut [u8], source: &[u8]) -> BatchResult {
    if destination[14..18] != source[14..18] {
        return BatchResult::TerminateBatch;
    }
    copy_latest(destination, source, ABS_MOUSE_MOVE_SIZE)
}

fn batch_scroll(destination: &mut [u8], source: &[u8]) -> BatchResult {
    match add_be_i16(destination, source, 8) {
        Some(sum) => {
            destination[10..12].copy_from_slice(&sum.to_be_bytes());
            BatchResult::Batched
        }
        None => BatchResult::TerminateBatch,
    }
}

fn batch_horizontal_scroll(destination: &mut [u8], source: &[u8]) -> BatchResult {
    match add_be_i16(destination, source, 8) {
        Some(_) => BatchResult::Batched,
        None => BatchResult::TerminateBatch,
    }
}

fn batch_multi_controller(destination: &mut [u8], source: &[u8]) -> BatchResult {
    if destination[12..14] != source[12..14] {
        return BatchResult::TerminateBatch;
    }
    if destination[10..12] != source[10..12] {
        return BatchResult::NotBatchable;
    }
    if destination[16..18] != source[16..18] || destination[30..32] != source[30..32] {
        return BatchResult::TerminateBatch;
    }
    copy_latest(destination, source, MULTI_CONTROLLER_SIZE)
}

fn batch_touch(destination: &mut [u8], source: &[u8]) -> BatchResult {
    if !is_move_or_hover(destination[8]) {
        return BatchResult::TerminateBatch;
    }
    if !is_move_or_hover(source[8]) {
        return BatchResult::TerminateBatch;
    }
    if destination[12..16] != source[12..16] {
        return BatchResult::NotBatchable;
    }
    if destination[8] != source[8] {
        return BatchResult::TerminateBatch;
    }
    copy_latest(destination, source, TOUCH_SIZE)
}

fn batch_pen(destination: &mut [u8], source: &[u8]) -> BatchResult {
    if !is_move_or_hover(destination[8]) {
        return BatchResult::TerminateBatch;
    }
    if destination[8] != source[8] {
        return BatchResult::TerminateBatch;
    }
    if destination[10] != source[10] {
        return BatchResult::TerminateBatch;
    }
    if destination[9] != source[9] {
        return BatchResult::TerminateBatch;
    }
    copy_latest(destination, source, PEN_SIZE)
}

fn batch_controller_touch(destination: &mut [u8], source: &[u8]) -> BatchResult {
    if !is_move_or_hover(destination[9]) {
        return BatchResult::TerminateBatch;
    }
    if destination[8] != source[8] {
        return BatchResult::NotBatchable;
    }
    if !is_move_or_hover(source[9]) {
        return BatchResult::TerminateBatch;
    }
    if destination[12..16] != source[12..16] {
        return BatchResult::NotBatchable;
    }
    if destination[9] != source[9] {
        return BatchResult::TerminateBatch;
    }
    copy_latest(destination, source, CONTROLLER_TOUCH_SIZE)
}

fn batch_controller_motion(destination: &mut [u8], source: &[u8]) -> BatchResult {
    if destination[8] != source[8] {
        return BatchResult::NotBatchable;
    }
    if destination[9] != source[9] {
        return BatchResult::NotBatchable;
    }
    copy_latest(destination, source, CONTROLLER_MOTION_SIZE)
}

pub fn batch(destination: &mut [u8], source: &[u8]) -> BatchResult {
    let magic = packet::magic(destination);
    if magic != packet::magic(source) {
        return BatchResult::TerminateBatch;
    }

    match magic {
        MOUSE_MOVE_REL_MAGIC_GEN5 => batch_relative_mouse(destination, source),
        MOUSE_MOVE_ABS_MAGIC => batch_absolute_mouse(destination, source),
        SCROLL_MAGIC_GEN5 => batch_scroll(destination, source),
        SS_HSCROLL_MAGIC => batch_horizontal_scroll(destination, source),
        MULTI_CONTROLLER_MAGIC_GEN5 => batch_multi_controller(destination, source),
        SS_TOUCH_MAGIC => batch_touch(destination, source),
        SS_PEN_MAGIC => batch_pen(destination, source),
        SS_CONTROLLER_TOUCH_MAGIC => batch_controller_touch(destination, source),
        SS_CONTROLLER_MOTION_MAGIC => batch_controller_motion(destination, source),
        _ => BatchResult::TerminateBatch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::packet::{
        LI_TOUCH_EVENT_DOWN, LI_TOUCH_EVENT_UP, MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5,
        MOUSE_BUTTON_SIZE, REL_MOUSE_MOVE_SIZE,
    };

    fn packet_with(size: usize, magic: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; size];
        bytes[..4].copy_from_slice(&((size - 4) as u32).to_be_bytes());
        bytes[4..8].copy_from_slice(&magic.to_le_bytes());
        bytes
    }

    fn relative(delta_x: i16, delta_y: i16) -> Vec<u8> {
        let mut bytes = packet_with(REL_MOUSE_MOVE_SIZE, MOUSE_MOVE_REL_MAGIC_GEN5);
        bytes[8..10].copy_from_slice(&delta_x.to_be_bytes());
        bytes[10..12].copy_from_slice(&delta_y.to_be_bytes());
        bytes
    }

    #[test]
    fn relative_moves_add_up_until_they_would_overflow() {
        let mut destination = relative(100, -20);
        assert_eq!(
            batch(&mut destination, &relative(5, -5)),
            BatchResult::Batched
        );
        assert_eq!(packet::be_i16(&destination, 8), 105);
        assert_eq!(packet::be_i16(&destination, 10), -25);

        let mut destination = relative(i16::MAX, 0);
        assert_eq!(
            batch(&mut destination, &relative(1, 0)),
            BatchResult::TerminateBatch
        );
        assert_eq!(packet::be_i16(&destination, 8), i16::MAX);

        let mut destination = relative(0, i16::MIN);
        assert_eq!(
            batch(&mut destination, &relative(0, -1)),
            BatchResult::TerminateBatch
        );
    }

    #[test]
    fn different_packet_types_never_batch() {
        let mut destination = relative(1, 1);
        let source = packet_with(MOUSE_BUTTON_SIZE, MOUSE_BUTTON_DOWN_EVENT_MAGIC_GEN5);
        assert_eq!(
            batch(&mut destination, &source),
            BatchResult::TerminateBatch
        );
        let mut button = source.clone();
        assert_eq!(batch(&mut button, &source), BatchResult::TerminateBatch);
    }

    #[test]
    fn absolute_moves_keep_the_latest_when_the_reference_size_is_unchanged() {
        let mut first = packet_with(ABS_MOUSE_MOVE_SIZE, MOUSE_MOVE_ABS_MAGIC);
        first[8..10].copy_from_slice(&10i16.to_be_bytes());
        first[14..16].copy_from_slice(&1920i16.to_be_bytes());
        first[16..18].copy_from_slice(&1080i16.to_be_bytes());
        let mut second = first.clone();
        second[8..10].copy_from_slice(&500i16.to_be_bytes());

        assert_eq!(batch(&mut first, &second), BatchResult::Batched);
        assert_eq!(packet::be_i16(&first, 8), 500);

        let mut resized = second.clone();
        resized[14..16].copy_from_slice(&1280i16.to_be_bytes());
        assert_eq!(batch(&mut first, &resized), BatchResult::TerminateBatch);
    }

    #[test]
    fn scrolls_sum_and_mirror_the_second_amount_field() {
        let mut first = packet_with(14, SCROLL_MAGIC_GEN5);
        first[8..10].copy_from_slice(&120i16.to_be_bytes());
        let mut second = packet_with(14, SCROLL_MAGIC_GEN5);
        second[8..10].copy_from_slice(&(-30i16).to_be_bytes());
        assert_eq!(batch(&mut first, &second), BatchResult::Batched);
        assert_eq!(packet::be_i16(&first, 8), 90);
        assert_eq!(packet::be_i16(&first, 10), 90);

        let mut huge = packet_with(14, SCROLL_MAGIC_GEN5);
        huge[8..10].copy_from_slice(&i16::MAX.to_be_bytes());
        assert_eq!(batch(&mut huge, &second.clone()), BatchResult::Batched);
        let mut positive = packet_with(14, SCROLL_MAGIC_GEN5);
        positive[8..10].copy_from_slice(&100i16.to_be_bytes());
        assert_eq!(batch(&mut huge, &positive), BatchResult::TerminateBatch);
    }

    #[test]
    fn horizontal_scrolls_sum() {
        let mut first = packet_with(10, SS_HSCROLL_MAGIC);
        first[8..10].copy_from_slice(&5i16.to_be_bytes());
        let second = first.clone();
        assert_eq!(batch(&mut first, &second), BatchResult::Batched);
        assert_eq!(packet::be_i16(&first, 8), 10);
    }

    fn controller(number: i16, mask: i16, buttons: u16, left_stick: i16) -> Vec<u8> {
        let mut bytes = packet_with(MULTI_CONTROLLER_SIZE, MULTI_CONTROLLER_MAGIC_GEN5);
        bytes[10..12].copy_from_slice(&number.to_le_bytes());
        bytes[12..14].copy_from_slice(&mask.to_le_bytes());
        bytes[16..18].copy_from_slice(&buttons.to_le_bytes());
        bytes[20..22].copy_from_slice(&left_stick.to_le_bytes());
        bytes
    }

    #[test]
    fn controller_states_batch_per_controller_and_button_state() {
        let mut first = controller(0, 1, 0x10, 100);
        assert_eq!(
            batch(&mut first, &controller(0, 1, 0x10, 200)),
            BatchResult::Batched
        );
        assert_eq!(packet::le_i16(&first, 20), 200);

        assert_eq!(
            batch(&mut first, &controller(0, 3, 0x10, 300)),
            BatchResult::TerminateBatch
        );
        assert_eq!(
            batch(&mut first, &controller(1, 1, 0x10, 300)),
            BatchResult::NotBatchable
        );
        assert_eq!(
            batch(&mut first, &controller(0, 1, 0x20, 300)),
            BatchResult::TerminateBatch
        );
        assert_eq!(packet::le_i16(&first, 20), 200);
    }

    fn touch(event_type: u8, pointer_id: u32, x: f32) -> Vec<u8> {
        let mut bytes = packet_with(TOUCH_SIZE, SS_TOUCH_MAGIC);
        bytes[8] = event_type;
        bytes[12..16].copy_from_slice(&pointer_id.to_le_bytes());
        bytes[16..20].copy_from_slice(&x.to_le_bytes());
        bytes
    }

    #[test]
    fn touch_moves_batch_for_the_same_pointer_only() {
        let mut first = touch(LI_TOUCH_EVENT_MOVE, 1, 0.1);
        assert_eq!(
            batch(&mut first, &touch(LI_TOUCH_EVENT_MOVE, 1, 0.5)),
            BatchResult::Batched
        );
        assert_eq!(packet::le_f32(&first, 16), 0.5);
        assert_eq!(
            batch(&mut first, &touch(LI_TOUCH_EVENT_MOVE, 2, 0.9)),
            BatchResult::NotBatchable
        );
        assert_eq!(
            batch(&mut first, &touch(LI_TOUCH_EVENT_DOWN, 1, 0.9)),
            BatchResult::TerminateBatch
        );
        let mut down = touch(LI_TOUCH_EVENT_DOWN, 1, 0.1);
        assert_eq!(
            batch(&mut down, &touch(LI_TOUCH_EVENT_DOWN, 1, 0.2)),
            BatchResult::TerminateBatch
        );
        let mut hover = touch(LI_TOUCH_EVENT_HOVER, 1, 0.1);
        assert_eq!(
            batch(&mut hover, &touch(LI_TOUCH_EVENT_MOVE, 1, 0.2)),
            BatchResult::TerminateBatch
        );
    }

    fn pen(event_type: u8, tool: u8, buttons: u8, x: f32) -> Vec<u8> {
        let mut bytes = packet_with(PEN_SIZE, SS_PEN_MAGIC);
        bytes[8] = event_type;
        bytes[9] = tool;
        bytes[10] = buttons;
        bytes[12..16].copy_from_slice(&x.to_le_bytes());
        bytes
    }

    #[test]
    fn pen_moves_batch_until_buttons_or_tool_change() {
        let mut first = pen(LI_TOUCH_EVENT_MOVE, 1, 0, 0.1);
        assert_eq!(
            batch(&mut first, &pen(LI_TOUCH_EVENT_MOVE, 1, 0, 0.3)),
            BatchResult::Batched
        );
        assert_eq!(packet::le_f32(&first, 12), 0.3);
        assert_eq!(
            batch(&mut first, &pen(LI_TOUCH_EVENT_MOVE, 1, 1, 0.4)),
            BatchResult::TerminateBatch
        );
        assert_eq!(
            batch(&mut first, &pen(LI_TOUCH_EVENT_MOVE, 2, 0, 0.4)),
            BatchResult::TerminateBatch
        );
        assert_eq!(
            batch(&mut first, &pen(LI_TOUCH_EVENT_HOVER, 1, 0, 0.4)),
            BatchResult::TerminateBatch
        );
    }

    fn controller_touch(number: u8, event_type: u8, pointer_id: u32) -> Vec<u8> {
        let mut bytes = packet_with(CONTROLLER_TOUCH_SIZE, SS_CONTROLLER_TOUCH_MAGIC);
        bytes[8] = number;
        bytes[9] = event_type;
        bytes[12..16].copy_from_slice(&pointer_id.to_le_bytes());
        bytes
    }

    #[test]
    fn controller_touch_batches_per_controller_and_pointer() {
        let mut first = controller_touch(0, LI_TOUCH_EVENT_MOVE, 1);
        assert_eq!(
            batch(&mut first, &controller_touch(0, LI_TOUCH_EVENT_MOVE, 1)),
            BatchResult::Batched
        );
        assert_eq!(
            batch(&mut first, &controller_touch(1, LI_TOUCH_EVENT_MOVE, 1)),
            BatchResult::NotBatchable
        );
        assert_eq!(
            batch(&mut first, &controller_touch(0, LI_TOUCH_EVENT_MOVE, 2)),
            BatchResult::NotBatchable
        );
        assert_eq!(
            batch(&mut first, &controller_touch(0, LI_TOUCH_EVENT_UP, 1)),
            BatchResult::TerminateBatch
        );
    }

    #[test]
    fn controller_motion_batches_per_controller_and_sensor() {
        let mut first = packet_with(CONTROLLER_MOTION_SIZE, SS_CONTROLLER_MOTION_MAGIC);
        first[8] = 0;
        first[9] = 1;
        first[12..16].copy_from_slice(&1.0f32.to_le_bytes());
        let mut same = first.clone();
        same[12..16].copy_from_slice(&2.0f32.to_le_bytes());
        assert_eq!(batch(&mut first, &same), BatchResult::Batched);
        assert_eq!(packet::le_f32(&first, 12), 2.0);

        let mut other_sensor = same.clone();
        other_sensor[9] = 2;
        assert_eq!(batch(&mut first, &other_sensor), BatchResult::NotBatchable);
        let mut other_controller = same.clone();
        other_controller[8] = 1;
        assert_eq!(
            batch(&mut first, &other_controller),
            BatchResult::NotBatchable
        );
    }
}
