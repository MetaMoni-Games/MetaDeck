use std::mem::size_of;

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, SendInput};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::desktop_retry;

pub fn send_inputs(inputs: &[INPUT], operation: &str) {
    if inputs.is_empty() {
        return;
    }
    let result = desktop_retry::submit_with_desktop_retry(|| {
        let injected = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) } as usize;
        if injected == inputs.len() {
            Ok(())
        } else {
            Err(windows::core::Error::from_thread())
        }
    });
    if let Err(error) = result {
        tracing::warn!("{}: {}", operation, error);
    }
}

pub fn cursor_position() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point.x, point.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sending_nothing_is_a_no_op() {
        send_inputs(&[], "submit nothing");
    }

    #[test]
    fn cursor_position_is_readable_without_moving_it() {
        let position = cursor_position().expect("cursor position on the interactive desktop");
        assert!(position.0.abs() < 100_000 && position.1.abs() < 100_000);
    }
}
