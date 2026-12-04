#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    SwitchDisplay(u32),
    ToggleCursor,
}
