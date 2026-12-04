use std::ffi::c_void;

use crate::dynlib::Library;
use crate::nvprefs::drs::{Drs, DwordSetting, NvStatus, ProfileHandle};
use crate::nvprefs::ids;
use crate::nvprefs::log::{error_message, info_message};

const UNICODE_STRING_MAX: usize = 2048;
const BINARY_DATA_MAX: usize = 4096;
const SHORT_STRING_MAX: usize = 64;
const DWORD_TYPE: u32 = 0;
const SETTING_UNION_WORDS: usize = (4 + BINARY_DATA_MAX) / 4;

const fn make_nvapi_version(size: usize, version: u32) -> u32 {
    (size as u32) | (version << 16)
}

#[repr(C)]
pub struct NvDrsSetting {
    pub version: u32,
    pub setting_name: [u16; UNICODE_STRING_MAX],
    pub setting_id: u32,
    pub setting_type: u32,
    pub setting_location: u32,
    pub is_current_predefined: u32,
    pub is_predefined_valid: u32,
    pub predefined_value: [u32; SETTING_UNION_WORDS],
    pub current_value: [u32; SETTING_UNION_WORDS],
}

pub const NVDRS_SETTING_VER1: u32 = make_nvapi_version(std::mem::size_of::<NvDrsSetting>(), 1);

impl NvDrsSetting {
    pub fn zeroed() -> Box<Self> {
        Box::new(Self {
            version: 0,
            setting_name: [0; UNICODE_STRING_MAX],
            setting_id: 0,
            setting_type: 0,
            setting_location: 0,
            is_current_predefined: 0,
            is_predefined_valid: 0,
            predefined_value: [0; SETTING_UNION_WORDS],
            current_value: [0; SETTING_UNION_WORDS],
        })
    }
}

#[repr(C)]
pub struct NvDrsApplicationV1 {
    pub version: u32,
    pub is_predefined: u32,
    pub app_name: [u16; UNICODE_STRING_MAX],
    pub user_friendly_name: [u16; UNICODE_STRING_MAX],
    pub launcher: [u16; UNICODE_STRING_MAX],
}

pub const NVDRS_APPLICATION_VER_V1: u32 =
    make_nvapi_version(std::mem::size_of::<NvDrsApplicationV1>(), 1);

#[repr(C)]
pub struct NvDrsProfileV1 {
    pub version: u32,
    pub profile_name: [u16; UNICODE_STRING_MAX],
    pub gpu_support: u32,
    pub is_predefined: u32,
    pub num_of_apps: u32,
    pub num_of_settings: u32,
}

pub const NVDRS_PROFILE_VER1: u32 = make_nvapi_version(std::mem::size_of::<NvDrsProfileV1>(), 1);

fn fill_nvapi_string(destination: &mut [u16; UNICODE_STRING_MAX], source: &str) {
    destination.fill(0);
    let wide: Vec<u16> = source.encode_utf16().collect();
    if wide.len() + 1 > UNICODE_STRING_MAX {
        return;
    }
    destination[..wide.len()].copy_from_slice(&wide);
}

type QueryInterface = unsafe extern "C" fn(u32) -> *mut c_void;
type GetErrorMessage = unsafe extern "C" fn(i32, *mut u8) -> i32;
type CreateSession = unsafe extern "C" fn(*mut usize) -> i32;
type SessionCall = unsafe extern "C" fn(usize) -> i32;
type CreateProfile = unsafe extern "C" fn(usize, *mut NvDrsProfileV1, *mut usize) -> i32;
type FindProfileByName = unsafe extern "C" fn(usize, *const u16, *mut usize) -> i32;
type CreateApplication = unsafe extern "C" fn(usize, usize, *mut NvDrsApplicationV1) -> i32;
type GetApplicationInfo =
    unsafe extern "C" fn(usize, usize, *const u16, *mut NvDrsApplicationV1) -> i32;
type SetSetting = unsafe extern "C" fn(usize, usize, *mut NvDrsSetting) -> i32;
type GetSetting = unsafe extern "C" fn(usize, usize, u32, *mut NvDrsSetting) -> i32;
type DeleteProfileSetting = unsafe extern "C" fn(usize, usize, u32) -> i32;
type GetBaseProfile = unsafe extern "C" fn(usize, *mut usize) -> i32;

struct Interfaces {
    get_error_message: Option<GetErrorMessage>,
    create_session: Option<CreateSession>,
    destroy_session: Option<SessionCall>,
    load_settings: Option<SessionCall>,
    save_settings: Option<SessionCall>,
    create_profile: Option<CreateProfile>,
    find_profile_by_name: Option<FindProfileByName>,
    create_application: Option<CreateApplication>,
    get_application_info: Option<GetApplicationInfo>,
    set_setting: Option<SetSetting>,
    get_setting: Option<GetSetting>,
    delete_profile_setting: Option<DeleteProfileSetting>,
    get_base_profile: Option<GetBaseProfile>,
}

fn resolve<T: Copy>(query_interface: QueryInterface, id: u32) -> Option<T> {
    assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
    let pointer = unsafe { query_interface(id) };
    if pointer.is_null() {
        None
    } else {
        Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&pointer) })
    }
}

fn status_of(code: i32) -> Result<(), NvStatus> {
    if code == NvStatus::OK.0 {
        Ok(())
    } else {
        Err(NvStatus(code))
    }
}

fn missing(interfaces_empty: bool) -> NvStatus {
    if interfaces_empty {
        NvStatus::API_NOT_INITIALIZED
    } else {
        NvStatus::NOT_SUPPORTED
    }
}

pub struct NvApiDrs {
    _library: Library,
    interfaces: Interfaces,
    session: usize,
}

unsafe impl Send for NvApiDrs {}

impl NvApiDrs {
    pub fn init() -> Option<Self> {
        let library = Library::load_system("nvapi64.dll");
        let Some(library) = library else {
            info_message("NvAPI_Initialize() failed, ignore if you don't have NVIDIA video card");
            return None;
        };
        let query_interface: Option<QueryInterface> =
            unsafe { library.function("nvapi_QueryInterface") };
        let Some(query_interface) = query_interface else {
            info_message("NvAPI_Initialize() failed, ignore if you don't have NVIDIA video card");
            return None;
        };

        let interfaces = Interfaces {
            get_error_message: resolve(query_interface, ids::GET_ERROR_MESSAGE),
            create_session: resolve(query_interface, ids::DRS_CREATE_SESSION),
            destroy_session: resolve(query_interface, ids::DRS_DESTROY_SESSION),
            load_settings: resolve(query_interface, ids::DRS_LOAD_SETTINGS),
            save_settings: resolve(query_interface, ids::DRS_SAVE_SETTINGS),
            create_profile: resolve(query_interface, ids::DRS_CREATE_PROFILE),
            find_profile_by_name: resolve(query_interface, ids::DRS_FIND_PROFILE_BY_NAME),
            create_application: resolve(query_interface, ids::DRS_CREATE_APPLICATION),
            get_application_info: resolve(query_interface, ids::DRS_GET_APPLICATION_INFO),
            set_setting: resolve(query_interface, ids::DRS_SET_SETTING),
            get_setting: resolve(query_interface, ids::DRS_GET_SETTING),
            delete_profile_setting: resolve(query_interface, ids::DRS_DELETE_PROFILE_SETTING),
            get_base_profile: resolve(query_interface, ids::DRS_GET_BASE_PROFILE),
        };

        let mut api = Self {
            _library: library,
            interfaces,
            session: 0,
        };

        let mut session: usize = 0;
        let created = match api.interfaces.create_session {
            Some(function) => status_of(unsafe { function(&mut session) }),
            None => Err(missing(false)),
        };
        if let Err(status) = created {
            error_message(&format!("NvAPI error: {}", api.error_message(status)));
            error_message("NvAPI_DRS_CreateSession() failed");
            return None;
        }
        api.session = session;

        if let Err(status) = api.load_settings() {
            error_message(&format!("NvAPI error: {}", api.error_message(status)));
            error_message("NvAPI_DRS_LoadSettings() failed");
            return None;
        }

        Some(api)
    }
}

impl Drop for NvApiDrs {
    fn drop(&mut self) {
        if self.session != 0
            && let Some(function) = self.interfaces.destroy_session
        {
            unsafe { function(self.session) };
            self.session = 0;
        }
    }
}

impl Drs for NvApiDrs {
    fn load_settings(&mut self) -> Result<(), NvStatus> {
        let function = self.interfaces.load_settings.ok_or(missing(false))?;
        status_of(unsafe { function(self.session) })
    }

    fn save_settings(&mut self) -> Result<(), NvStatus> {
        let function = self.interfaces.save_settings.ok_or(missing(false))?;
        status_of(unsafe { function(self.session) })
    }

    fn get_base_profile(&mut self) -> Result<ProfileHandle, NvStatus> {
        let function = self.interfaces.get_base_profile.ok_or(missing(false))?;
        let mut profile: usize = 0;
        status_of(unsafe { function(self.session, &mut profile) })?;
        Ok(ProfileHandle(profile))
    }

    fn get_setting(&mut self, profile: ProfileHandle, id: u32) -> Result<DwordSetting, NvStatus> {
        let function = self.interfaces.get_setting.ok_or(missing(false))?;
        let mut setting = NvDrsSetting::zeroed();
        setting.version = NVDRS_SETTING_VER1;
        status_of(unsafe { function(self.session, profile.0, id, &mut *setting) })?;
        Ok(DwordSetting {
            location: setting.setting_location,
            value: setting.current_value[0],
        })
    }

    fn set_dword_setting(
        &mut self,
        profile: ProfileHandle,
        id: u32,
        value: u32,
    ) -> Result<(), NvStatus> {
        let function = self.interfaces.set_setting.ok_or(missing(false))?;
        let mut setting = NvDrsSetting::zeroed();
        setting.version = NVDRS_SETTING_VER1;
        setting.setting_id = id;
        setting.setting_type = DWORD_TYPE;
        setting.setting_location = crate::nvprefs::drs::CURRENT_PROFILE_LOCATION;
        setting.current_value[0] = value;
        status_of(unsafe { function(self.session, profile.0, &mut *setting) })
    }

    fn delete_profile_setting(&mut self, profile: ProfileHandle, id: u32) -> Result<(), NvStatus> {
        let function = self
            .interfaces
            .delete_profile_setting
            .ok_or(missing(false))?;
        status_of(unsafe { function(self.session, profile.0, id) })
    }

    fn find_profile_by_name(&mut self, name: &str) -> Result<ProfileHandle, NvStatus> {
        let function = self.interfaces.find_profile_by_name.ok_or(missing(false))?;
        let mut wide_name = [0u16; UNICODE_STRING_MAX];
        fill_nvapi_string(&mut wide_name, name);
        let mut profile: usize = 0;
        status_of(unsafe { function(self.session, wide_name.as_ptr(), &mut profile) })?;
        Ok(ProfileHandle(profile))
    }

    fn create_profile(&mut self, name: &str) -> Result<ProfileHandle, NvStatus> {
        let function = self.interfaces.create_profile.ok_or(missing(false))?;
        let mut profile_info = NvDrsProfileV1 {
            version: NVDRS_PROFILE_VER1,
            profile_name: [0; UNICODE_STRING_MAX],
            gpu_support: 0,
            is_predefined: 0,
            num_of_apps: 0,
            num_of_settings: 0,
        };
        fill_nvapi_string(&mut profile_info.profile_name, name);
        let mut profile: usize = 0;
        status_of(unsafe { function(self.session, &mut profile_info, &mut profile) })?;
        Ok(ProfileHandle(profile))
    }

    fn get_application_info(
        &mut self,
        profile: ProfileHandle,
        app_name: &str,
    ) -> Result<(), NvStatus> {
        let function = self.interfaces.get_application_info.ok_or(missing(false))?;
        let mut wide_name = [0u16; UNICODE_STRING_MAX];
        fill_nvapi_string(&mut wide_name, app_name);
        let mut application = NvDrsApplicationV1 {
            version: NVDRS_APPLICATION_VER_V1,
            is_predefined: 0,
            app_name: [0; UNICODE_STRING_MAX],
            user_friendly_name: [0; UNICODE_STRING_MAX],
            launcher: [0; UNICODE_STRING_MAX],
        };
        status_of(unsafe {
            function(
                self.session,
                profile.0,
                wide_name.as_ptr(),
                &mut application,
            )
        })
    }

    fn create_application(
        &mut self,
        profile: ProfileHandle,
        app_name: &str,
    ) -> Result<(), NvStatus> {
        let function = self.interfaces.create_application.ok_or(missing(false))?;
        let mut application = NvDrsApplicationV1 {
            version: NVDRS_APPLICATION_VER_V1,
            is_predefined: 0,
            app_name: [0; UNICODE_STRING_MAX],
            user_friendly_name: [0; UNICODE_STRING_MAX],
            launcher: [0; UNICODE_STRING_MAX],
        };
        fill_nvapi_string(&mut application.app_name, app_name);
        fill_nvapi_string(&mut application.user_friendly_name, app_name);
        fill_nvapi_string(&mut application.launcher, "");
        status_of(unsafe { function(self.session, profile.0, &mut application) })
    }

    fn error_message(&self, status: NvStatus) -> String {
        let Some(function) = self.interfaces.get_error_message else {
            return format!("status {}", status.0);
        };
        let mut message = [0u8; SHORT_STRING_MAX];
        let result = unsafe { function(status.0, message.as_mut_ptr()) };
        if result != NvStatus::OK.0 {
            return format!("status {}", status.0);
        }
        let length = message
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(message.len());
        String::from_utf8_lossy(&message[..length]).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nvprefs::ids::{OGL_CPL_PREFER_DXPRESENT_ID, PREFERRED_PSTATE_ID};

    #[test]
    fn struct_sizes_follow_the_header_layout() {
        assert_eq!(
            std::mem::size_of::<NvDrsSetting>(),
            4 + 4096 + 5 * 4 + 2 * 4100
        );
        assert_eq!(std::mem::size_of::<NvDrsApplicationV1>(), 2 * 4 + 3 * 4096);
        assert_eq!(std::mem::size_of::<NvDrsProfileV1>(), 4 + 4096 + 4 * 4);
    }

    #[test]
    fn versions_encode_size_and_revision() {
        assert_eq!(NVDRS_SETTING_VER1, 12320 | (1 << 16));
        assert_eq!(NVDRS_APPLICATION_VER_V1, 12296 | (1 << 16));
        assert_eq!(NVDRS_PROFILE_VER1, 4116 | (1 << 16));
    }

    #[test]
    fn nvapi_strings_are_nul_terminated_utf16() {
        let mut buffer = [0xFFFFu16; UNICODE_STRING_MAX];
        fill_nvapi_string(&mut buffer, "SunshineStream");
        assert_eq!(String::from_utf16_lossy(&buffer[..14]), "SunshineStream");
        assert!(buffer[14..].iter().all(|unit| *unit == 0));
    }

    #[test]
    fn read_only_probe_of_the_live_driver_profile() {
        let Some(mut drs) = NvApiDrs::init() else {
            return;
        };
        let base = drs.get_base_profile().expect("base profile");
        for id in [OGL_CPL_PREFER_DXPRESENT_ID, PREFERRED_PSTATE_ID] {
            match drs.get_setting(base, id) {
                Ok(setting) => println!("setting {id:#x}: {setting:?}"),
                Err(status) => {
                    println!(
                        "setting {id:#x}: {} ({})",
                        drs.error_message(status),
                        status.0
                    );
                    assert_eq!(status, NvStatus::SETTING_NOT_FOUND);
                }
            }
        }
        match drs.find_profile_by_name("SunshineStream") {
            Ok(_) => println!("profile SunshineStream exists"),
            Err(status) => println!("profile SunshineStream: {}", drs.error_message(status)),
        }
        assert!(drs.find_profile_by_name("winsys-no-such-profile").is_err());
        assert!(!drs.error_message(NvStatus::SETTING_NOT_FOUND).is_empty());
    }
}
