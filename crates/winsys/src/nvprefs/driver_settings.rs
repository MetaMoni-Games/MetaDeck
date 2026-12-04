use thiserror::Error;

use crate::nvprefs::drs::{CURRENT_PROFILE_LOCATION, Drs, NvStatus};
use crate::nvprefs::ids::{
    OGL_CPL_PREFER_DXPRESENT_ID, OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED, PREFERRED_PSTATE_ID,
    PREFERRED_PSTATE_PREFER_MAX,
};
use crate::nvprefs::log::{error_message, info_message};
use crate::nvprefs::undo_data::UndoData;

pub const APPLICATION_PROFILE_NAME: &str = "SunshineStream";

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
#[error("NVIDIA driver settings operation failed")]
pub struct DriverSettingsError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NvprefsOptions {
    pub opengl_vulkan_on_dxgi: bool,
    pub sunshine_high_power_mode: bool,
}

impl Default for NvprefsOptions {
    fn default() -> Self {
        Self {
            opengl_vulkan_on_dxgi: true,
            sunshine_high_power_mode: true,
        }
    }
}

fn nvapi_error_message(drs: &dyn Drs, status: NvStatus) {
    error_message(&format!("NvAPI error: {}", drs.error_message(status)));
}

pub fn restore_global_profile_to_undo(
    drs: &mut dyn Drs,
    undo_data: &UndoData,
) -> Result<(), DriverSettingsError> {
    let Some(swapchain_data) = undo_data.opengl_swapchain() else {
        return Ok(());
    };

    let profile = match drs.get_base_profile() {
        Ok(profile) => profile,
        Err(status) => {
            nvapi_error_message(drs, status);
            error_message("NvAPI_DRS_GetBaseProfile() failed");
            return Err(DriverSettingsError);
        }
    };

    match drs.get_setting(profile, OGL_CPL_PREFER_DXPRESENT_ID) {
        Ok(setting)
            if setting.location == CURRENT_PROFILE_LOCATION
                && setting.value == swapchain_data.our_value =>
        {
            if let Some(undo_value) = swapchain_data.undo_value {
                if let Err(status) =
                    drs.set_dword_setting(profile, OGL_CPL_PREFER_DXPRESENT_ID, undo_value)
                {
                    nvapi_error_message(drs, status);
                    error_message("NvAPI_DRS_SetSetting() OGL_CPL_PREFER_DXPRESENT failed");
                    return Err(DriverSettingsError);
                }
            } else if let Err(status) =
                drs.delete_profile_setting(profile, OGL_CPL_PREFER_DXPRESENT_ID)
                && status != NvStatus::SETTING_NOT_FOUND
            {
                nvapi_error_message(drs, status);
                error_message("NvAPI_DRS_DeleteProfileSetting() OGL_CPL_PREFER_DXPRESENT failed");
                return Err(DriverSettingsError);
            }

            info_message("Restored OGL_CPL_PREFER_DXPRESENT for base profile");
            Ok(())
        }
        Ok(_) | Err(NvStatus::SETTING_NOT_FOUND) => {
            info_message(
                "OGL_CPL_PREFER_DXPRESENT has been changed from our value in base profile, not restoring",
            );
            Ok(())
        }
        Err(_) => {
            error_message("NvAPI_DRS_GetSetting() OGL_CPL_PREFER_DXPRESENT failed");
            Err(DriverSettingsError)
        }
    }
}

pub fn check_and_modify_global_profile(
    drs: &mut dyn Drs,
    options: &NvprefsOptions,
) -> Result<Option<UndoData>, DriverSettingsError> {
    if !options.opengl_vulkan_on_dxgi {
        return Ok(None);
    }

    let profile = match drs.get_base_profile() {
        Ok(profile) => profile,
        Err(status) => {
            nvapi_error_message(drs, status);
            error_message("NvAPI_DRS_GetBaseProfile() failed");
            return Err(DriverSettingsError);
        }
    };

    let current = drs.get_setting(profile, OGL_CPL_PREFER_DXPRESENT_ID);
    match current {
        Err(NvStatus::SETTING_NOT_FOUND) => {}
        Ok(setting) if setting.value != OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED => {}
        Ok(_) => return Ok(None),
        Err(status) => {
            nvapi_error_message(drs, status);
            error_message("NvAPI_DRS_GetSetting() OGL_CPL_PREFER_DXPRESENT failed");
            return Err(DriverSettingsError);
        }
    }

    let mut undo_data = UndoData::new();
    undo_data.set_opengl_swapchain(
        OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED,
        current.ok().map(|setting| setting.value),
    );

    if let Err(status) = drs.set_dword_setting(
        profile,
        OGL_CPL_PREFER_DXPRESENT_ID,
        OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED,
    ) {
        nvapi_error_message(drs, status);
        error_message("NvAPI_DRS_SetSetting() OGL_CPL_PREFER_DXPRESENT failed");
        return Err(DriverSettingsError);
    }

    info_message(
        "Changed OGL_CPL_PREFER_DXPRESENT to OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED for base profile",
    );
    Ok(Some(undo_data))
}

pub fn check_and_modify_application_profile(
    drs: &mut dyn Drs,
    options: &NvprefsOptions,
    application_path: &str,
) -> Result<bool, DriverSettingsError> {
    let mut modified = false;

    let profile = match drs.find_profile_by_name(APPLICATION_PROFILE_NAME) {
        Ok(profile) => profile,
        Err(_) => match drs.create_profile(APPLICATION_PROFILE_NAME) {
            Ok(profile) => {
                modified = true;
                profile
            }
            Err(status) => {
                nvapi_error_message(drs, status);
                error_message("NvAPI_DRS_CreateProfile() failed");
                return Err(DriverSettingsError);
            }
        },
    };

    if drs.get_application_info(profile, application_path).is_err() {
        if let Err(status) = drs.create_application(profile, application_path) {
            nvapi_error_message(drs, status);
            error_message("NvAPI_DRS_CreateApplication() failed");
            return Err(DriverSettingsError);
        }
        modified = true;
    }

    let current = drs.get_setting(profile, PREFERRED_PSTATE_ID);

    if !options.sunshine_high_power_mode {
        if let Ok(setting) = current
            && setting.location == CURRENT_PROFILE_LOCATION
        {
            if let Err(status) = drs.delete_profile_setting(profile, PREFERRED_PSTATE_ID)
                && status != NvStatus::SETTING_NOT_FOUND
            {
                nvapi_error_message(drs, status);
                error_message("NvAPI_DRS_DeleteProfileSetting() PREFERRED_PSTATE failed");
                return Err(DriverSettingsError);
            }
            modified = true;

            info_message(&format!("Removed PREFERRED_PSTATE for {application_path}"));
        }
    } else {
        let needs_update = match current {
            Ok(setting) => {
                setting.location != CURRENT_PROFILE_LOCATION
                    || setting.value != PREFERRED_PSTATE_PREFER_MAX
            }
            Err(_) => true,
        };
        if needs_update {
            if let Err(status) =
                drs.set_dword_setting(profile, PREFERRED_PSTATE_ID, PREFERRED_PSTATE_PREFER_MAX)
            {
                nvapi_error_message(drs, status);
                error_message("NvAPI_DRS_SetSetting() PREFERRED_PSTATE failed");
                return Err(DriverSettingsError);
            }
            modified = true;

            info_message(&format!(
                "Changed PREFERRED_PSTATE to PREFERRED_PSTATE_PREFER_MAX for {application_path}"
            ));
        }
    }

    Ok(modified)
}

#[cfg(test)]
pub(crate) mod mock {
    use std::collections::HashMap;

    use crate::nvprefs::drs::{Drs, DwordSetting, NvStatus, ProfileHandle};

    pub const BASE_PROFILE: ProfileHandle = ProfileHandle(1);

    #[derive(Default)]
    pub struct MockDrs {
        pub settings: HashMap<(usize, u32), DwordSetting>,
        pub profiles: HashMap<String, ProfileHandle>,
        pub applications: Vec<(usize, String)>,
        pub saves: usize,
        pub loads: usize,
        pub fail_save: bool,
        pub fail_set: bool,
        next_profile: usize,
    }

    impl MockDrs {
        pub fn new() -> Self {
            Self {
                next_profile: 10,
                ..Self::default()
            }
        }

        pub fn put(&mut self, profile: ProfileHandle, id: u32, location: u32, value: u32) {
            self.settings
                .insert((profile.0, id), DwordSetting { location, value });
        }
    }

    impl Drs for MockDrs {
        fn load_settings(&mut self) -> Result<(), NvStatus> {
            self.loads += 1;
            Ok(())
        }

        fn save_settings(&mut self) -> Result<(), NvStatus> {
            if self.fail_save {
                return Err(NvStatus(-1));
            }
            self.saves += 1;
            Ok(())
        }

        fn get_base_profile(&mut self) -> Result<ProfileHandle, NvStatus> {
            Ok(BASE_PROFILE)
        }

        fn get_setting(
            &mut self,
            profile: ProfileHandle,
            id: u32,
        ) -> Result<DwordSetting, NvStatus> {
            self.settings
                .get(&(profile.0, id))
                .copied()
                .ok_or(NvStatus::SETTING_NOT_FOUND)
        }

        fn set_dword_setting(
            &mut self,
            profile: ProfileHandle,
            id: u32,
            value: u32,
        ) -> Result<(), NvStatus> {
            if self.fail_set {
                return Err(NvStatus(-1));
            }
            self.put(profile, id, 0, value);
            Ok(())
        }

        fn delete_profile_setting(
            &mut self,
            profile: ProfileHandle,
            id: u32,
        ) -> Result<(), NvStatus> {
            self.settings
                .remove(&(profile.0, id))
                .map(|_| ())
                .ok_or(NvStatus::SETTING_NOT_FOUND)
        }

        fn find_profile_by_name(&mut self, name: &str) -> Result<ProfileHandle, NvStatus> {
            self.profiles.get(name).copied().ok_or(NvStatus(-1))
        }

        fn create_profile(&mut self, name: &str) -> Result<ProfileHandle, NvStatus> {
            self.next_profile += 1;
            let handle = ProfileHandle(self.next_profile);
            self.profiles.insert(name.to_string(), handle);
            Ok(handle)
        }

        fn get_application_info(
            &mut self,
            profile: ProfileHandle,
            app_name: &str,
        ) -> Result<(), NvStatus> {
            if self
                .applications
                .iter()
                .any(|(owner, name)| *owner == profile.0 && name == app_name)
            {
                Ok(())
            } else {
                Err(NvStatus(-1))
            }
        }

        fn create_application(
            &mut self,
            profile: ProfileHandle,
            app_name: &str,
        ) -> Result<(), NvStatus> {
            self.applications.push((profile.0, app_name.to_string()));
            Ok(())
        }

        fn error_message(&self, status: NvStatus) -> String {
            format!("mock status {}", status.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mock::{BASE_PROFILE, MockDrs};
    use super::*;

    const EXE: &str = "meta-deck-host.exe";

    #[test]
    fn global_profile_sets_missing_setting_and_records_absent_undo() {
        let mut drs = MockDrs::new();
        let undo = check_and_modify_global_profile(&mut drs, &NvprefsOptions::default())
            .expect("ok")
            .expect("undo data");
        let swapchain = undo.opengl_swapchain().expect("swapchain");
        assert_eq!(swapchain.our_value, OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED);
        assert_eq!(swapchain.undo_value, None);
        assert_eq!(
            drs.get_setting(BASE_PROFILE, OGL_CPL_PREFER_DXPRESENT_ID)
                .expect("set")
                .value,
            OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED
        );
    }

    #[test]
    fn global_profile_records_previous_value() {
        let mut drs = MockDrs::new();
        drs.put(
            BASE_PROFILE,
            OGL_CPL_PREFER_DXPRESENT_ID,
            CURRENT_PROFILE_LOCATION,
            2,
        );
        let undo = check_and_modify_global_profile(&mut drs, &NvprefsOptions::default())
            .expect("ok")
            .expect("undo data");
        assert_eq!(
            undo.opengl_swapchain().expect("swapchain").undo_value,
            Some(2)
        );
    }

    #[test]
    fn global_profile_already_enabled_needs_nothing() {
        let mut drs = MockDrs::new();
        drs.put(
            BASE_PROFILE,
            OGL_CPL_PREFER_DXPRESENT_ID,
            CURRENT_PROFILE_LOCATION,
            OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED,
        );
        assert_eq!(
            check_and_modify_global_profile(&mut drs, &NvprefsOptions::default()),
            Ok(None)
        );
    }

    #[test]
    fn global_profile_respects_the_option() {
        let mut drs = MockDrs::new();
        let options = NvprefsOptions {
            opengl_vulkan_on_dxgi: false,
            ..NvprefsOptions::default()
        };
        assert_eq!(
            check_and_modify_global_profile(&mut drs, &options),
            Ok(None)
        );
        assert!(drs.settings.is_empty());
    }

    #[test]
    fn global_profile_set_failure_is_an_error() {
        let mut drs = MockDrs::new();
        drs.fail_set = true;
        assert!(check_and_modify_global_profile(&mut drs, &NvprefsOptions::default()).is_err());
    }

    #[test]
    fn restore_puts_back_the_previous_value() {
        let mut drs = MockDrs::new();
        drs.put(
            BASE_PROFILE,
            OGL_CPL_PREFER_DXPRESENT_ID,
            CURRENT_PROFILE_LOCATION,
            2,
        );
        let undo = check_and_modify_global_profile(&mut drs, &NvprefsOptions::default())
            .expect("ok")
            .expect("undo");
        restore_global_profile_to_undo(&mut drs, &undo).expect("restore");
        assert_eq!(
            drs.get_setting(BASE_PROFILE, OGL_CPL_PREFER_DXPRESENT_ID)
                .expect("value")
                .value,
            2
        );
    }

    #[test]
    fn restore_deletes_a_setting_that_was_absent() {
        let mut drs = MockDrs::new();
        let undo = check_and_modify_global_profile(&mut drs, &NvprefsOptions::default())
            .expect("ok")
            .expect("undo");
        restore_global_profile_to_undo(&mut drs, &undo).expect("restore");
        assert!(
            drs.get_setting(BASE_PROFILE, OGL_CPL_PREFER_DXPRESENT_ID)
                .is_err()
        );
    }

    #[test]
    fn restore_restores_a_zero_value_instead_of_deleting() {
        let mut drs = MockDrs::new();
        drs.put(
            BASE_PROFILE,
            OGL_CPL_PREFER_DXPRESENT_ID,
            CURRENT_PROFILE_LOCATION,
            0,
        );
        let undo = check_and_modify_global_profile(&mut drs, &NvprefsOptions::default())
            .expect("ok")
            .expect("undo");
        restore_global_profile_to_undo(&mut drs, &undo).expect("restore");
        assert_eq!(
            drs.get_setting(BASE_PROFILE, OGL_CPL_PREFER_DXPRESENT_ID)
                .expect("value")
                .value,
            0
        );
    }

    #[test]
    fn restore_leaves_externally_changed_values_alone() {
        let mut drs = MockDrs::new();
        let undo = check_and_modify_global_profile(&mut drs, &NvprefsOptions::default())
            .expect("ok")
            .expect("undo");
        drs.put(
            BASE_PROFILE,
            OGL_CPL_PREFER_DXPRESENT_ID,
            CURRENT_PROFILE_LOCATION,
            0,
        );
        restore_global_profile_to_undo(&mut drs, &undo).expect("restore");
        assert_eq!(
            drs.get_setting(BASE_PROFILE, OGL_CPL_PREFER_DXPRESENT_ID)
                .expect("value")
                .value,
            0
        );
    }

    #[test]
    fn restore_without_swapchain_data_is_a_no_op() {
        let mut drs = MockDrs::new();
        assert!(restore_global_profile_to_undo(&mut drs, &UndoData::new()).is_ok());
        assert!(drs.settings.is_empty());
    }

    #[test]
    fn application_profile_is_created_with_app_and_power_setting() {
        let mut drs = MockDrs::new();
        let modified =
            check_and_modify_application_profile(&mut drs, &NvprefsOptions::default(), EXE)
                .expect("ok");
        assert!(modified);
        let profile = drs.profiles[APPLICATION_PROFILE_NAME];
        assert!(drs.applications.contains(&(profile.0, EXE.to_string())));
        assert_eq!(
            drs.get_setting(profile, PREFERRED_PSTATE_ID)
                .expect("power")
                .value,
            PREFERRED_PSTATE_PREFER_MAX
        );
    }

    #[test]
    fn application_profile_second_run_changes_nothing() {
        let mut drs = MockDrs::new();
        let options = NvprefsOptions::default();
        check_and_modify_application_profile(&mut drs, &options, EXE).expect("first");
        assert!(!check_and_modify_application_profile(&mut drs, &options, EXE).expect("second"));
    }

    #[test]
    fn application_profile_fixes_a_wrong_power_value() {
        let mut drs = MockDrs::new();
        let options = NvprefsOptions::default();
        check_and_modify_application_profile(&mut drs, &options, EXE).expect("first");
        let profile = drs.profiles[APPLICATION_PROFILE_NAME];
        drs.put(profile, PREFERRED_PSTATE_ID, CURRENT_PROFILE_LOCATION, 0);
        assert!(check_and_modify_application_profile(&mut drs, &options, EXE).expect("fix"));
        assert_eq!(
            drs.get_setting(profile, PREFERRED_PSTATE_ID)
                .expect("power")
                .value,
            PREFERRED_PSTATE_PREFER_MAX
        );
    }

    #[test]
    fn application_profile_without_high_power_removes_the_setting() {
        let mut drs = MockDrs::new();
        check_and_modify_application_profile(&mut drs, &NvprefsOptions::default(), EXE)
            .expect("first");
        let options = NvprefsOptions {
            sunshine_high_power_mode: false,
            ..NvprefsOptions::default()
        };
        assert!(check_and_modify_application_profile(&mut drs, &options, EXE).expect("remove"));
        let profile = drs.profiles[APPLICATION_PROFILE_NAME];
        assert!(drs.get_setting(profile, PREFERRED_PSTATE_ID).is_err());
        assert!(!check_and_modify_application_profile(&mut drs, &options, EXE).expect("again"));
    }

    #[test]
    fn profile_name_is_sunshines() {
        assert_eq!(APPLICATION_PROFILE_NAME, "SunshineStream");
    }
}
