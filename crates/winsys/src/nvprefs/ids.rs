pub const GET_ERROR_MESSAGE: u32 = 0x6c2d048c;
pub const DRS_CREATE_SESSION: u32 = 0x0694d52e;
pub const DRS_DESTROY_SESSION: u32 = 0xdad9cff8;
pub const DRS_LOAD_SETTINGS: u32 = 0x375dbd6b;
pub const DRS_SAVE_SETTINGS: u32 = 0xfcbc7e14;
pub const DRS_CREATE_PROFILE: u32 = 0xcc176068;
pub const DRS_FIND_PROFILE_BY_NAME: u32 = 0x7e4a9a0b;
pub const DRS_CREATE_APPLICATION: u32 = 0x4347a9de;
pub const DRS_GET_APPLICATION_INFO: u32 = 0xed1f8c69;
pub const DRS_SET_SETTING: u32 = 0x577dd202;
pub const DRS_GET_SETTING: u32 = 0x73bf8338;
pub const DRS_DELETE_PROFILE_SETTING: u32 = 0xe4a26362;
pub const DRS_GET_BASE_PROFILE: u32 = 0xda8466a0;

pub const OGL_CPL_PREFER_DXPRESENT_ID: u32 = 0x20D690F8;
pub const OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED: u32 = 0x00000001;
pub const PREFERRED_PSTATE_ID: u32 = 0x1057EB71;
pub const PREFERRED_PSTATE_PREFER_MAX: u32 = 0x00000001;

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = include_str!("../../vendor/nvapi/nvapi_interface.h");
    const SETTINGS_HEADER: &str = include_str!("../../vendor/nvapi/NvApiDriverSettings.h");

    fn header_has(name: &str, id: u32) {
        let needle = format!("{{ \"{name}\", {id:#010x} }}");
        assert!(
            HEADER.contains(&needle),
            "{needle} not found in nvapi_interface.h"
        );
    }

    fn settings_header_has(name: &str, id: u32) {
        let mut found = false;
        for line in SETTINGS_HEADER.lines() {
            let trimmed = line.trim().to_lowercase();
            if trimmed.starts_with(&name.to_lowercase()) && trimmed.contains(&format!("{id:#010x}"))
            {
                found = true;
            }
        }
        assert!(
            found,
            "{name} = {id:#010x} not found in NvApiDriverSettings.h"
        );
    }

    #[test]
    fn ids_match_header() {
        header_has("NvAPI_GetErrorMessage", GET_ERROR_MESSAGE);
        header_has("NvAPI_DRS_CreateSession", DRS_CREATE_SESSION);
        header_has("NvAPI_DRS_DestroySession", DRS_DESTROY_SESSION);
        header_has("NvAPI_DRS_LoadSettings", DRS_LOAD_SETTINGS);
        header_has("NvAPI_DRS_SaveSettings", DRS_SAVE_SETTINGS);
        header_has("NvAPI_DRS_CreateProfile", DRS_CREATE_PROFILE);
        header_has("NvAPI_DRS_FindProfileByName", DRS_FIND_PROFILE_BY_NAME);
        header_has("NvAPI_DRS_CreateApplication", DRS_CREATE_APPLICATION);
        header_has("NvAPI_DRS_GetApplicationInfo", DRS_GET_APPLICATION_INFO);
        header_has("NvAPI_DRS_SetSetting", DRS_SET_SETTING);
        header_has("NvAPI_DRS_GetSetting", DRS_GET_SETTING);
        header_has("NvAPI_DRS_DeleteProfileSetting", DRS_DELETE_PROFILE_SETTING);
        header_has("NvAPI_DRS_GetBaseProfile", DRS_GET_BASE_PROFILE);
    }

    #[test]
    fn setting_ids_match_header() {
        settings_header_has("OGL_CPL_PREFER_DXPRESENT_ID", OGL_CPL_PREFER_DXPRESENT_ID);
        settings_header_has(
            "OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED",
            OGL_CPL_PREFER_DXPRESENT_PREFER_ENABLED,
        );
        settings_header_has("PREFERRED_PSTATE_ID", PREFERRED_PSTATE_ID);
        settings_header_has("PREFERRED_PSTATE_PREFER_MAX", PREFERRED_PSTATE_PREFER_MAX);
    }
}
