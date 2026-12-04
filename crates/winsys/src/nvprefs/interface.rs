use std::path::PathBuf;

use crate::nvprefs::api::NvApiDrs;
use crate::nvprefs::driver_settings::{
    NvprefsOptions, check_and_modify_application_profile, check_and_modify_global_profile,
    restore_global_profile_to_undo,
};
use crate::nvprefs::drs::Drs;
use crate::nvprefs::log::{error_message, info_message};
use crate::nvprefs::undo_data::UndoData;
use crate::nvprefs::undo_file::{OpenError, UndoFile};

pub const UNDO_FILE_NAME: &str = "nvprefs_undo.json";

type DrsLoader = Box<dyn Fn() -> Option<Box<dyn Drs>> + Send>;

pub fn current_executable_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "meta-deck-host.exe".to_string())
}

pub struct NvprefsInterface {
    options: NvprefsOptions,
    undo_file_path: PathBuf,
    application_path: String,
    loader: DrsLoader,
    drs: Option<Box<dyn Drs>>,
    undo_data: Option<UndoData>,
    undo_file: Option<UndoFile>,
}

impl NvprefsInterface {
    pub fn new(state_dir: impl Into<PathBuf>, options: NvprefsOptions) -> Self {
        Self::with_loader(
            state_dir,
            options,
            current_executable_name(),
            Box::new(|| NvApiDrs::init().map(|drs| Box::new(drs) as Box<dyn Drs>)),
        )
    }

    pub fn with_loader(
        state_dir: impl Into<PathBuf>,
        options: NvprefsOptions,
        application_path: String,
        loader: DrsLoader,
    ) -> Self {
        let state_dir: PathBuf = state_dir.into();
        Self {
            options,
            undo_file_path: state_dir.join(UNDO_FILE_NAME),
            application_path,
            loader,
            drs: None,
            undo_data: None,
            undo_file: None,
        }
    }

    pub fn undo_file_path(&self) -> &std::path::Path {
        &self.undo_file_path
    }

    pub fn load(&mut self) -> bool {
        if self.drs.is_none() {
            self.drs = (self.loader)();
        }
        self.drs.is_some()
    }

    pub fn unload(&mut self) {
        self.drs = None;
    }

    pub fn owning_undo_file(&self) -> bool {
        self.undo_file.is_some()
    }

    pub fn restore_from_and_delete_undo_file_if_exists(&mut self) -> bool {
        let Some(drs) = self.drs.as_mut() else {
            return false;
        };

        match UndoFile::open_existing(&self.undo_file_path) {
            Ok(mut undo_file) => {
                info_message("Opened undo file from previous improper termination");
                if let Some(undo_data) = undo_file.read_undo_data() {
                    if restore_global_profile_to_undo(drs.as_mut(), &undo_data).is_ok()
                        && drs.save_settings().is_ok()
                    {
                        info_message(
                            "Restored global profile settings from undo file - deleting the file",
                        );
                    } else {
                        error_message(
                            "Failed to restore global profile settings from undo file, deleting the file anyway",
                        );
                    }
                } else {
                    error_message("Coulnd't read undo file, deleting the file anyway");
                }

                if !undo_file.delete_file() {
                    error_message("Couldn't delete undo file");
                    return false;
                }
                true
            }
            Err(OpenError::AccessDenied) => {
                error_message(
                    "Couldn't open undo file from previous improper termination, or confirm that there's no such file",
                );
                false
            }
            Err(OpenError::NotFound) => true,
        }
    }

    pub fn modify_application_profile(&mut self) -> bool {
        let Some(drs) = self.drs.as_mut() else {
            return false;
        };

        match check_and_modify_application_profile(
            drs.as_mut(),
            &self.options,
            &self.application_path,
        ) {
            Err(_) => {
                error_message("Failed to modify application profile settings");
                false
            }
            Ok(true) => {
                if drs.save_settings().is_ok() {
                    info_message("Modified application profile settings");
                    true
                } else {
                    error_message("Couldn't save application profile settings");
                    false
                }
            }
            Ok(false) => {
                info_message("No need to modify application profile settings");
                true
            }
        }
    }

    pub fn modify_global_profile(&mut self) -> bool {
        let Some(drs) = self.drs.as_mut() else {
            return false;
        };

        let undo_data = match check_and_modify_global_profile(drs.as_mut(), &self.options) {
            Err(_) => {
                error_message("Couldn't modify global profile settings");
                return false;
            }
            Ok(None) => {
                info_message("No need to modify global profile settings");
                return true;
            }
            Ok(Some(undo_data)) => undo_data,
        };

        let committed = Self::make_undo_and_commit(
            drs.as_mut(),
            &self.undo_file_path,
            &mut self.undo_file,
            &mut self.undo_data,
            undo_data,
        );
        if !committed {
            let _ = drs.load_settings();
            return false;
        }
        true
    }

    fn make_undo_and_commit(
        drs: &mut dyn Drs,
        undo_file_path: &std::path::Path,
        undo_file: &mut Option<UndoFile>,
        stored_undo_data: &mut Option<UndoData>,
        undo_data: UndoData,
    ) -> bool {
        if undo_file.is_none() {
            if let Some(parent) = undo_file_path.parent()
                && std::fs::create_dir_all(parent).is_err()
            {
                error_message("Couldn't create undo folder");
                return false;
            }

            *undo_file = UndoFile::create_new(undo_file_path);
            if undo_file.is_none() {
                error_message("Couldn't create undo file");
                return false;
            }
        }

        match stored_undo_data {
            Some(existing) => existing.merge(&undo_data),
            None => *stored_undo_data = Some(undo_data),
        }

        let file = undo_file.as_mut().expect("undo file was created above");
        let data = stored_undo_data
            .as_ref()
            .expect("undo data was stored above");
        if !file.write_undo_data(data) {
            error_message("Couldn't write to undo file - deleting the file");
            if !file.delete_file() {
                error_message("Couldn't delete undo file");
            }
            return false;
        }

        if drs.save_settings().is_err() {
            error_message("Couldn't save global profile settings");
            return false;
        }

        true
    }

    pub fn restore_global_profile(&mut self) -> bool {
        let (Some(drs), Some(undo_data), Some(undo_file)) = (
            self.drs.as_mut(),
            self.undo_data.as_ref(),
            self.undo_file.as_mut(),
        ) else {
            return false;
        };

        if restore_global_profile_to_undo(drs.as_mut(), undo_data).is_ok()
            && drs.save_settings().is_ok()
        {
            if !undo_file.delete_file() {
                error_message("Couldn't delete undo file");
                return false;
            }
            self.undo_data = None;
            self.undo_file = None;
            true
        } else {
            error_message("Couldn't restore global profile settings");
            false
        }
    }

    pub fn apply_profiles(&mut self) {
        if self.load() {
            if !self.owning_undo_file() {
                self.restore_from_and_delete_undo_file_if_exists();
            }
            self.modify_application_profile();
            self.modify_global_profile();
            self.unload();
        }
    }

    pub fn restore_on_exit(&mut self) {
        if self.owning_undo_file() && self.load() {
            self.restore_global_profile();
            self.unload();
        }
    }
}

impl Drop for NvprefsInterface {
    fn drop(&mut self) {
        if self.owning_undo_file() && self.load() {
            self.restore_global_profile();
        }
        self.unload();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::nvprefs::driver_settings::APPLICATION_PROFILE_NAME;
    use crate::nvprefs::driver_settings::mock::{BASE_PROFILE, MockDrs};
    use crate::nvprefs::drs::{CURRENT_PROFILE_LOCATION, DwordSetting, NvStatus, ProfileHandle};
    use crate::nvprefs::ids::{
        OGL_CPL_PREFER_DXPRESENT_ID, OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED, PREFERRED_PSTATE_ID,
    };

    struct SharedDrs(Arc<Mutex<MockDrs>>);

    impl Drs for SharedDrs {
        fn load_settings(&mut self) -> Result<(), NvStatus> {
            self.0.lock().expect("lock").load_settings()
        }
        fn save_settings(&mut self) -> Result<(), NvStatus> {
            self.0.lock().expect("lock").save_settings()
        }
        fn get_base_profile(&mut self) -> Result<ProfileHandle, NvStatus> {
            self.0.lock().expect("lock").get_base_profile()
        }
        fn get_setting(
            &mut self,
            profile: ProfileHandle,
            id: u32,
        ) -> Result<DwordSetting, NvStatus> {
            self.0.lock().expect("lock").get_setting(profile, id)
        }
        fn set_dword_setting(
            &mut self,
            profile: ProfileHandle,
            id: u32,
            value: u32,
        ) -> Result<(), NvStatus> {
            self.0
                .lock()
                .expect("lock")
                .set_dword_setting(profile, id, value)
        }
        fn delete_profile_setting(
            &mut self,
            profile: ProfileHandle,
            id: u32,
        ) -> Result<(), NvStatus> {
            self.0
                .lock()
                .expect("lock")
                .delete_profile_setting(profile, id)
        }
        fn find_profile_by_name(&mut self, name: &str) -> Result<ProfileHandle, NvStatus> {
            self.0.lock().expect("lock").find_profile_by_name(name)
        }
        fn create_profile(&mut self, name: &str) -> Result<ProfileHandle, NvStatus> {
            self.0.lock().expect("lock").create_profile(name)
        }
        fn get_application_info(
            &mut self,
            profile: ProfileHandle,
            app_name: &str,
        ) -> Result<(), NvStatus> {
            self.0
                .lock()
                .expect("lock")
                .get_application_info(profile, app_name)
        }
        fn create_application(
            &mut self,
            profile: ProfileHandle,
            app_name: &str,
        ) -> Result<(), NvStatus> {
            self.0
                .lock()
                .expect("lock")
                .create_application(profile, app_name)
        }
        fn error_message(&self, status: NvStatus) -> String {
            self.0.lock().expect("lock").error_message(status)
        }
    }

    fn interface_with(
        dir: &std::path::Path,
        mock: &Arc<Mutex<MockDrs>>,
        options: NvprefsOptions,
    ) -> NvprefsInterface {
        let shared = Arc::clone(mock);
        NvprefsInterface::with_loader(
            dir,
            options,
            "meta-deck-host.exe".to_string(),
            Box::new(move || Some(Box::new(SharedDrs(Arc::clone(&shared))) as Box<dyn Drs>)),
        )
    }

    fn swapchain_value(mock: &Arc<Mutex<MockDrs>>) -> Option<u32> {
        mock.lock()
            .expect("lock")
            .settings
            .get(&(BASE_PROFILE.0, OGL_CPL_PREFER_DXPRESENT_ID))
            .map(|setting| setting.value)
    }

    #[test]
    fn loader_failure_means_not_loaded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut interface = NvprefsInterface::with_loader(
            dir.path(),
            NvprefsOptions::default(),
            "x.exe".to_string(),
            Box::new(|| None),
        );
        assert!(!interface.load());
        assert!(!interface.modify_application_profile());
        assert!(!interface.modify_global_profile());
        assert!(!interface.restore_from_and_delete_undo_file_if_exists());
        assert!(!interface.restore_global_profile());
    }

    #[test]
    fn apply_modifies_both_profiles_and_creates_the_undo_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mock = Arc::new(Mutex::new(MockDrs::new()));
        let mut interface = interface_with(dir.path(), &mock, NvprefsOptions::default());
        interface.apply_profiles();

        assert!(interface.owning_undo_file());
        assert!(dir.path().join(UNDO_FILE_NAME).exists());
        assert_eq!(
            swapchain_value(&mock),
            Some(OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED)
        );
        let guard = mock.lock().expect("lock");
        let profile = guard.profiles[APPLICATION_PROFILE_NAME];
        assert!(
            guard
                .settings
                .contains_key(&(profile.0, PREFERRED_PSTATE_ID))
        );
        assert!(guard.saves >= 2);
    }

    #[test]
    fn restore_global_profile_reverts_and_deletes_the_undo_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mock = Arc::new(Mutex::new(MockDrs::new()));
        mock.lock().expect("lock").put(
            BASE_PROFILE,
            OGL_CPL_PREFER_DXPRESENT_ID,
            CURRENT_PROFILE_LOCATION,
            2,
        );
        let mut interface = interface_with(dir.path(), &mock, NvprefsOptions::default());
        interface.apply_profiles();
        assert_eq!(
            swapchain_value(&mock),
            Some(OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED)
        );

        assert!(interface.load());
        assert!(interface.restore_global_profile());
        assert_eq!(swapchain_value(&mock), Some(2));
        assert!(!interface.owning_undo_file());
        assert!(!dir.path().join(UNDO_FILE_NAME).exists());
    }

    #[test]
    fn dropping_the_interface_restores_the_global_profile() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mock = Arc::new(Mutex::new(MockDrs::new()));
        {
            let mut interface = interface_with(dir.path(), &mock, NvprefsOptions::default());
            interface.apply_profiles();
            assert_eq!(
                swapchain_value(&mock),
                Some(OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED)
            );
        }
        assert_eq!(swapchain_value(&mock), None);
        assert!(!dir.path().join(UNDO_FILE_NAME).exists());
    }

    #[test]
    fn undo_file_from_a_crashed_run_is_applied_and_deleted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mock = Arc::new(Mutex::new(MockDrs::new()));
        mock.lock().expect("lock").put(
            BASE_PROFILE,
            OGL_CPL_PREFER_DXPRESENT_ID,
            CURRENT_PROFILE_LOCATION,
            OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED,
        );
        let mut undo = UndoData::new();
        undo.set_opengl_swapchain(OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED, Some(2));
        let mut crashed = UndoFile::create_new(&dir.path().join(UNDO_FILE_NAME)).expect("create");
        assert!(crashed.write_undo_data(&undo));
        drop(crashed);

        let options = NvprefsOptions {
            opengl_vulkan_on_dxgi: false,
            ..NvprefsOptions::default()
        };
        let mut interface = interface_with(dir.path(), &mock, options);
        assert!(interface.load());
        assert!(interface.restore_from_and_delete_undo_file_if_exists());
        assert_eq!(swapchain_value(&mock), Some(2));
        assert!(!dir.path().join(UNDO_FILE_NAME).exists());
    }

    #[test]
    fn missing_undo_file_is_fine() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mock = Arc::new(Mutex::new(MockDrs::new()));
        let mut interface = interface_with(dir.path(), &mock, NvprefsOptions::default());
        assert!(interface.load());
        assert!(interface.restore_from_and_delete_undo_file_if_exists());
    }

    #[test]
    fn second_apply_merges_undo_data_without_losing_the_original() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mock = Arc::new(Mutex::new(MockDrs::new()));
        let mut interface = interface_with(dir.path(), &mock, NvprefsOptions::default());
        interface.apply_profiles();
        mock.lock().expect("lock").put(
            BASE_PROFILE,
            OGL_CPL_PREFER_DXPRESENT_ID,
            CURRENT_PROFILE_LOCATION,
            0,
        );
        interface.apply_profiles();
        assert_eq!(
            swapchain_value(&mock),
            Some(OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED)
        );
        drop(interface);
        assert_eq!(swapchain_value(&mock), Some(0));
    }

    #[test]
    fn failed_save_reverts_by_reloading() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mock = Arc::new(Mutex::new(MockDrs::new()));
        let mut interface = interface_with(dir.path(), &mock, NvprefsOptions::default());
        assert!(interface.load());
        let loads_before = mock.lock().expect("lock").loads;
        mock.lock().expect("lock").fail_save = true;
        assert!(!interface.modify_global_profile());
        assert!(mock.lock().expect("lock").loads > loads_before);
    }

    #[test]
    fn unload_then_load_reuses_the_loader() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mock = Arc::new(Mutex::new(MockDrs::new()));
        let mut interface = interface_with(dir.path(), &mock, NvprefsOptions::default());
        assert!(interface.load());
        interface.unload();
        assert!(!interface.modify_application_profile());
        assert!(interface.load());
        assert!(interface.modify_application_profile());
    }

    #[test]
    fn executable_name_comes_from_current_exe() {
        let name = current_executable_name();
        assert!(name.to_lowercase().ends_with(".exe"), "{name}");
    }
}
