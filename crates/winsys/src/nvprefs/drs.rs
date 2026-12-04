#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NvStatus(pub i32);

impl NvStatus {
    pub const OK: Self = Self(0);
    pub const LIBRARY_NOT_FOUND: Self = Self(-2);
    pub const API_NOT_INITIALIZED: Self = Self(-4);
    pub const NOT_SUPPORTED: Self = Self(-104);
    pub const SETTING_NOT_FOUND: Self = Self(-160);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProfileHandle(pub usize);

pub const CURRENT_PROFILE_LOCATION: u32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DwordSetting {
    pub location: u32,
    pub value: u32,
}

pub trait Drs: Send {
    fn load_settings(&mut self) -> Result<(), NvStatus>;
    fn save_settings(&mut self) -> Result<(), NvStatus>;
    fn get_base_profile(&mut self) -> Result<ProfileHandle, NvStatus>;
    fn get_setting(&mut self, profile: ProfileHandle, id: u32) -> Result<DwordSetting, NvStatus>;
    fn set_dword_setting(
        &mut self,
        profile: ProfileHandle,
        id: u32,
        value: u32,
    ) -> Result<(), NvStatus>;
    fn delete_profile_setting(&mut self, profile: ProfileHandle, id: u32) -> Result<(), NvStatus>;
    fn find_profile_by_name(&mut self, name: &str) -> Result<ProfileHandle, NvStatus>;
    fn create_profile(&mut self, name: &str) -> Result<ProfileHandle, NvStatus>;
    fn get_application_info(
        &mut self,
        profile: ProfileHandle,
        app_name: &str,
    ) -> Result<(), NvStatus>;
    fn create_application(
        &mut self,
        profile: ProfileHandle,
        app_name: &str,
    ) -> Result<(), NvStatus>;
    fn error_message(&self, status: NvStatus) -> String;
}
