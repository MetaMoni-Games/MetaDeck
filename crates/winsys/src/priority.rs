use tracing::warn;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadDescription, SetThreadPriority, THREAD_PRIORITY,
    THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_HIGHEST,
    THREAD_PRIORITY_NORMAL,
};
use windows::core::PCWSTR;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadPriority {
    Low,
    Normal,
    High,
    Critical,
}

impl ThreadPriority {
    pub fn win32_value(self) -> THREAD_PRIORITY {
        match self {
            Self::Low => THREAD_PRIORITY_BELOW_NORMAL,
            Self::Normal => THREAD_PRIORITY_NORMAL,
            Self::High => THREAD_PRIORITY_ABOVE_NORMAL,
            Self::Critical => THREAD_PRIORITY_HIGHEST,
        }
    }
}

pub fn adjust_thread_priority(priority: ThreadPriority) {
    let win32_priority = priority.win32_value();
    if let Err(err) = unsafe { SetThreadPriority(GetCurrentThread(), win32_priority) } {
        warn!(
            "Unable to set thread priority to {}: {}",
            win32_priority.0,
            err.code().0 & 0xFFFF
        );
    }
}

pub fn set_thread_name(name: &str) {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    wide.push(0);
    if let Err(err) = unsafe { SetThreadDescription(GetCurrentThread(), PCWSTR(wide.as_ptr())) } {
        tracing::error!("SetThreadDescription failed: {}", err.code().0);
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Threading::GetThreadPriority;

    use super::*;

    fn current() -> i32 {
        unsafe { GetThreadPriority(GetCurrentThread()) }
    }

    #[test]
    fn win32_values_follow_sunshine() {
        assert_eq!(
            ThreadPriority::Low.win32_value(),
            THREAD_PRIORITY_BELOW_NORMAL
        );
        assert_eq!(ThreadPriority::Normal.win32_value(), THREAD_PRIORITY_NORMAL);
        assert_eq!(
            ThreadPriority::High.win32_value(),
            THREAD_PRIORITY_ABOVE_NORMAL
        );
        assert_eq!(
            ThreadPriority::Critical.win32_value(),
            THREAD_PRIORITY_HIGHEST
        );
    }

    #[test]
    fn priority_is_applied_and_reset() {
        let handle = std::thread::spawn(|| {
            let original = current();
            for priority in [
                ThreadPriority::Low,
                ThreadPriority::High,
                ThreadPriority::Critical,
                ThreadPriority::Normal,
            ] {
                adjust_thread_priority(priority);
                assert_eq!(current(), priority.win32_value().0);
            }
            assert_eq!(original, THREAD_PRIORITY_NORMAL.0);
        });
        handle.join().expect("thread");
    }

    #[test]
    fn thread_name_round_trips() {
        let handle = std::thread::spawn(|| {
            set_thread_name("winsys-test");
            let description = unsafe {
                windows::Win32::System::Threading::GetThreadDescription(GetCurrentThread())
            }
            .expect("description");
            let text = unsafe { description.to_string() }.expect("utf16");
            assert_eq!(text, "winsys-test");
        });
        handle.join().expect("thread");
    }
}
