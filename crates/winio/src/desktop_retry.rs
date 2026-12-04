use std::cell::Cell;

use windows::Win32::Foundation::GENERIC_ALL;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_ACCESS_FLAGS, DF_ALLOWOTHERACCOUNTHOOK, OpenInputDesktop,
    SetThreadDesktop,
};

thread_local! {
    static LAST_KNOWN_INPUT_DESKTOP: Cell<isize> = const { Cell::new(0) };
}

pub fn retry_with_desktop_sync<E>(
    known_desktop: &mut isize,
    mut submit: impl FnMut() -> Result<(), E>,
    sync_thread_desktop: impl FnOnce() -> isize,
) -> Result<(), E> {
    let mut error = match submit() {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    let desktop = sync_thread_desktop();
    if *known_desktop != desktop {
        *known_desktop = desktop;
        match submit() {
            Ok(()) => return Ok(()),
            Err(retry_error) => error = retry_error,
        }
    }
    Err(error)
}

pub fn sync_thread_desktop_with_win32() -> isize {
    let Ok(desktop) = (unsafe {
        OpenInputDesktop(
            DF_ALLOWOTHERACCOUNTHOOK,
            false,
            DESKTOP_ACCESS_FLAGS(GENERIC_ALL.0),
        )
    }) else {
        return 0;
    };
    let _ = unsafe { SetThreadDesktop(desktop) };
    let _ = unsafe { CloseDesktop(desktop) };
    desktop.0 as isize
}

pub fn submit_with_desktop_retry<E>(submit: impl FnMut() -> Result<(), E>) -> Result<(), E> {
    LAST_KNOWN_INPUT_DESKTOP.with(|known| {
        let mut desktop = known.get();
        let result = retry_with_desktop_sync(&mut desktop, submit, sync_thread_desktop_with_win32);
        known.set(desktop);
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn success_on_first_attempt_never_syncs_the_desktop() {
        let mut known = 0isize;
        let mut synced = false;
        let result: Result<(), u32> = retry_with_desktop_sync(
            &mut known,
            || Ok(()),
            || {
                synced = true;
                1
            },
        );
        assert!(result.is_ok());
        assert!(!synced);
        assert_eq!(known, 0);
    }

    #[test]
    fn failure_with_a_new_desktop_retries_once_and_remembers_it() {
        let mut known = 0isize;
        let attempts = RefCell::new(0u32);
        let result: Result<(), u32> = retry_with_desktop_sync(
            &mut known,
            || {
                let mut count = attempts.borrow_mut();
                *count += 1;
                if *count == 1 { Err(5) } else { Ok(()) }
            },
            || 77,
        );
        assert!(result.is_ok());
        assert_eq!(*attempts.borrow(), 2);
        assert_eq!(known, 77);
    }

    #[test]
    fn failure_on_a_known_desktop_is_not_retried() {
        let mut known = 77isize;
        let attempts = RefCell::new(0u32);
        let result: Result<(), u32> = retry_with_desktop_sync(
            &mut known,
            || {
                *attempts.borrow_mut() += 1;
                Err(5)
            },
            || 77,
        );
        assert_eq!(result, Err(5));
        assert_eq!(*attempts.borrow(), 1);
    }

    #[test]
    fn failure_after_the_retry_reports_the_retry_error() {
        let mut known = 1isize;
        let attempts = RefCell::new(0u32);
        let result: Result<(), u32> = retry_with_desktop_sync(
            &mut known,
            || {
                let mut count = attempts.borrow_mut();
                *count += 1;
                Err(*count)
            },
            || 2,
        );
        assert_eq!(result, Err(2));
        assert_eq!(known, 2);
    }

    #[test]
    fn unavailable_input_desktop_with_unchanged_identity_does_not_retry() {
        let mut known = 0isize;
        let attempts = RefCell::new(0u32);
        let result: Result<(), u32> = retry_with_desktop_sync(
            &mut known,
            || {
                *attempts.borrow_mut() += 1;
                Err(9)
            },
            || 0,
        );
        assert_eq!(result, Err(9));
        assert_eq!(*attempts.borrow(), 1);
    }
}
