use windows::Win32::Foundation::HANDLE;
use windows::core::Owned;

#[derive(Debug)]
pub struct OwnedHandle(Owned<HANDLE>);

unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    pub fn new(handle: HANDLE) -> OwnedHandle {
        OwnedHandle(unsafe { Owned::new(handle) })
    }

    pub fn raw(&self) -> HANDLE {
        *self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn owned_handle_can_cross_threads() {
        assert_send_sync::<OwnedHandle>();
    }
}
