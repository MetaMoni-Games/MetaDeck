use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadDescription, SetThreadPriority, THREAD_PRIORITY,
    THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_HIGHEST,
    THREAD_PRIORITY_NORMAL,
};
use windows::core::HSTRING;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadPriority {
    Low,
    Normal,
    High,
    Critical,
}

impl ThreadPriority {
    pub fn win32_priority(self) -> THREAD_PRIORITY {
        match self {
            ThreadPriority::Low => THREAD_PRIORITY_BELOW_NORMAL,
            ThreadPriority::Normal => THREAD_PRIORITY_NORMAL,
            ThreadPriority::High => THREAD_PRIORITY_ABOVE_NORMAL,
            ThreadPriority::Critical => THREAD_PRIORITY_HIGHEST,
        }
    }
}

pub fn adjust_thread_priority(priority: ThreadPriority) {
    let win32_priority = priority.win32_priority();
    let result = unsafe { SetThreadPriority(GetCurrentThread(), win32_priority) };
    if let Err(error) = result {
        tracing::warn!(
            "Unable to set thread priority to {}: {}",
            win32_priority.0,
            error
        );
    }
}

pub fn set_thread_name(name: &str) {
    let wide_name = HSTRING::from(name);
    let result = unsafe { SetThreadDescription(GetCurrentThread(), &wide_name) };
    if let Err(error) = result {
        tracing::error!("SetThreadDescription failed: {}", error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priorities_map_like_sunshine_misc() {
        assert_eq!(
            ThreadPriority::Low.win32_priority(),
            THREAD_PRIORITY_BELOW_NORMAL
        );
        assert_eq!(
            ThreadPriority::Normal.win32_priority(),
            THREAD_PRIORITY_NORMAL
        );
        assert_eq!(
            ThreadPriority::High.win32_priority(),
            THREAD_PRIORITY_ABOVE_NORMAL
        );
        assert_eq!(
            ThreadPriority::Critical.win32_priority(),
            THREAD_PRIORITY_HIGHEST
        );
    }
}
