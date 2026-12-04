use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExA,
};
use windows::core::PCSTR;

pub struct Library {
    module: HMODULE,
}

unsafe impl Send for Library {}

unsafe impl Sync for Library {}

impl Library {
    pub fn load_system(name: &str) -> Option<Self> {
        let mut text = name.as_bytes().to_vec();
        text.push(0);
        let module =
            unsafe { LoadLibraryExA(PCSTR(text.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .ok()?;
        Some(Self { module })
    }

    pub unsafe fn function<T: Copy>(&self, name: &str) -> Option<T> {
        assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<usize>());
        let mut text = name.as_bytes().to_vec();
        text.push(0);
        let pointer = unsafe { GetProcAddress(self.module, PCSTR(text.as_ptr())) }?;
        Some(unsafe {
            std::mem::transmute_copy::<unsafe extern "system" fn() -> isize, T>(&pointer)
        })
    }
}
