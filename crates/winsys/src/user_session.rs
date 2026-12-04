use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use tracing::{debug, error, warn};
use windows::Win32::Foundation::{GENERIC_ALL, GetLastError, HANDLE};
use windows::Win32::Security::{
    AllocateAndInitializeSid, CheckTokenMembership, CreateWellKnownSid, FreeSid,
    GetTokenInformation, ImpersonateLoggedOnUser, PSID, RevertToSelf, SECURITY_MAX_SID_SIZE,
    SECURITY_NT_AUTHORITY, TOKEN_ELEVATION_TYPE, TOKEN_LINKED_TOKEN, TokenElevationType,
    TokenElevationTypeDefault, TokenElevationTypeFull, TokenElevationTypeLimited, TokenLinkedToken,
    WinLocalSystemSid,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, RegCloseKey, RegOpenCurrentUser,
    RegOpenUserClassesRoot, RegOverridePredefKey,
};
use windows::Win32::System::RemoteDesktop::{WTSGetActiveConsoleSessionId, WTSQueryUserToken};
use windows::core::BOOL;

use crate::process::RunError;

const NO_CONSOLE_SESSION: u32 = 0xFFFF_FFFF;
const SECURITY_BUILTIN_DOMAIN_RID: u32 = 0x20;
const DOMAIN_ALIAS_RID_ADMINS: u32 = 0x220;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    Normal,
    Elevated,
}

impl From<bool> for Elevation {
    fn from(elevated: bool) -> Self {
        if elevated {
            Self::Elevated
        } else {
            Self::Normal
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevationType {
    Default,
    Full,
    Limited,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenPlan {
    UseAsIs,
    WarnNotAdministratorThenUseAsIs,
    UseLinkedToken,
}

pub fn plan_token(
    elevation: Elevation,
    elevation_type: ElevationType,
    user_is_admin: impl FnOnce() -> bool,
) -> TokenPlan {
    if elevation == Elevation::Elevated {
        if elevation_type == ElevationType::Default && !user_is_admin() {
            return TokenPlan::WarnNotAdministratorThenUseAsIs;
        }
        if elevation_type == ElevationType::Limited {
            return TokenPlan::UseLinkedToken;
        }
    }
    TokenPlan::UseAsIs
}

impl From<TOKEN_ELEVATION_TYPE> for ElevationType {
    fn from(value: TOKEN_ELEVATION_TYPE) -> Self {
        if value == TokenElevationTypeDefault {
            Self::Default
        } else if value == TokenElevationTypeFull {
            Self::Full
        } else if value == TokenElevationTypeLimited {
            Self::Limited
        } else {
            Self::Unknown
        }
    }
}

#[derive(Debug)]
pub struct UserToken(OwnedHandle);

impl UserToken {
    fn from_handle(handle: HANDLE) -> Self {
        Self(unsafe { OwnedHandle::from_raw_handle(handle.0) })
    }

    pub fn raw(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

pub fn is_running_as_system() -> bool {
    let mut sid_buffer = [0u8; SECURITY_MAX_SID_SIZE as usize];
    let mut size = SECURITY_MAX_SID_SIZE;
    let sid = PSID(sid_buffer.as_mut_ptr().cast::<c_void>());
    if let Err(err) = unsafe { CreateWellKnownSid(WinLocalSystemSid, None, Some(sid), &mut size) } {
        error!(
            "Failed to create a SID for the local system account. This may happen if the system is out of memory or if the SID buffer is too small: {}",
            err.code().0 & 0xFFFF
        );
        return false;
    }

    let mut member = BOOL(0);
    if let Err(err) = unsafe { CheckTokenMembership(None, sid, &mut member) } {
        error!(
            "Failed to check token membership: {}",
            err.code().0 & 0xFFFF
        );
        return false;
    }
    member.as_bool()
}

fn is_user_admin(user_token: HANDLE) -> bool {
    let mut administrators = PSID::default();
    let allocated = unsafe {
        AllocateAndInitializeSid(
            &SECURITY_NT_AUTHORITY,
            2,
            SECURITY_BUILTIN_DOMAIN_RID,
            DOMAIN_ALIAS_RID_ADMINS,
            0,
            0,
            0,
            0,
            0,
            0,
            &mut administrators,
        )
    };
    if let Err(err) = allocated {
        error!(
            "Unable to allocate SID to check administrative access: {}",
            err.code().0 & 0xFFFF
        );
        return false;
    }

    let mut member = BOOL(0);
    if unsafe { CheckTokenMembership(Some(user_token), administrators, &mut member) }.is_err() {
        member = BOOL(0);
        error!(
            "Failed to verify token membership for administrative access: {}",
            unsafe { GetLastError() }.0
        );
    }
    unsafe { FreeSid(administrators) };
    member.as_bool()
}

pub fn retrieve_users_token(elevation: Elevation) -> Option<UserToken> {
    let console_session_id = unsafe { WTSGetActiveConsoleSessionId() };
    if console_session_id == NO_CONSOLE_SESSION {
        warn!(
            "There isn't an active user session, therefore it is not possible to execute commands under the users profile."
        );
        return None;
    }

    let mut raw_token = HANDLE::default();
    if unsafe { WTSQueryUserToken(console_session_id, &mut raw_token) }.is_err() {
        debug!(
            "QueryUserToken failed, this would prevent commands from launching under the users profile."
        );
        return None;
    }
    let user_token = UserToken::from_handle(raw_token);

    let mut elevation_type = TOKEN_ELEVATION_TYPE::default();
    let mut size: u32 = 0;
    let queried = unsafe {
        GetTokenInformation(
            user_token.raw(),
            TokenElevationType,
            Some((&mut elevation_type as *mut TOKEN_ELEVATION_TYPE).cast::<c_void>()),
            std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut size,
        )
    };
    if let Err(err) = queried {
        debug!(
            "Retrieving token information failed: {}",
            err.code().0 & 0xFFFF
        );
        return None;
    }

    let plan = plan_token(elevation, ElevationType::from(elevation_type), || {
        is_user_admin(user_token.raw())
    });
    match plan {
        TokenPlan::UseAsIs => Some(user_token),
        TokenPlan::WarnNotAdministratorThenUseAsIs => {
            warn!(
                "This command requires elevation and the current user account logged in does not have administrator rights. For security reasons Sunshine will retain the same access level as the current user and will not elevate it."
            );
            Some(user_token)
        }
        TokenPlan::UseLinkedToken => {
            let mut linked = TOKEN_LINKED_TOKEN::default();
            let queried = unsafe {
                GetTokenInformation(
                    user_token.raw(),
                    TokenLinkedToken,
                    Some((&mut linked as *mut TOKEN_LINKED_TOKEN).cast::<c_void>()),
                    std::mem::size_of::<TOKEN_LINKED_TOKEN>() as u32,
                    &mut size,
                )
            };
            if let Err(err) = queried {
                error!(
                    "Retrieving linked token information failed: {}",
                    err.code().0 & 0xFFFF
                );
                return None;
            }
            Some(UserToken::from_handle(linked.LinkedToken))
        }
    }
}

pub fn impersonate_current_user(
    user_token: &UserToken,
    callback: impl FnOnce(),
) -> Result<(), RunError> {
    if let Err(err) = unsafe { ImpersonateLoggedOnUser(user_token.raw()) } {
        error!("Failed to impersonate user: {}", err.code().0 & 0xFFFF);
        return Err(RunError::PermissionDenied);
    }

    callback();

    if let Err(err) = unsafe { RevertToSelf() } {
        error!(
            "Failed to revert to self after impersonation: {}",
            err.code().0 & 0xFFFF
        );
        std::process::abort();
    }
    Ok(())
}

struct OwnedKey(HKEY);

impl Drop for OwnedKey {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }
}

pub fn override_per_user_predefined_keys(token: Option<&UserToken>) -> bool {
    let mut user_classes_root = OwnedKey(HKEY::default());
    if let Some(token) = token {
        let status = unsafe {
            RegOpenUserClassesRoot(token.raw(), None, GENERIC_ALL.0, &mut user_classes_root.0)
        };
        if status.is_err() {
            error!("Failed to open classes root for target user: {}", status.0);
            return false;
        }
    }

    let mut user_key = OwnedKey(HKEY::default());
    if let Some(token) = token {
        let _ = impersonate_current_user(token, || {
            let status = unsafe { RegOpenCurrentUser(GENERIC_ALL.0, &mut user_key.0) };
            if status.is_err() {
                error!("Failed to open user key for target user: {}", status.0);
                user_key.0 = HKEY::default();
            }
        });
        if user_key.0.is_invalid() {
            return false;
        }
    }

    let new_classes_root = (!user_classes_root.0.is_invalid()).then_some(user_classes_root.0);
    let status = unsafe { RegOverridePredefKey(HKEY_CLASSES_ROOT, new_classes_root) };
    if status.is_err() {
        error!("Failed to override HKEY_CLASSES_ROOT: {}", status.0);
        return false;
    }

    let new_user_key = (!user_key.0.is_invalid()).then_some(user_key.0);
    let status = unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, new_user_key) };
    if status.is_err() {
        error!("Failed to override HKEY_CURRENT_USER: {}", status.0);
        let _ = unsafe { RegOverridePredefKey(HKEY_CLASSES_ROOT, None) };
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never_asked() -> bool {
        panic!("administrator check must not run");
    }

    #[test]
    fn elevated_flag_maps_to_the_elevation() {
        assert_eq!(Elevation::from(true), Elevation::Elevated);
        assert_eq!(Elevation::from(false), Elevation::Normal);
    }

    #[test]
    fn normal_commands_use_the_token_as_is() {
        for kind in [
            ElevationType::Default,
            ElevationType::Full,
            ElevationType::Limited,
            ElevationType::Unknown,
        ] {
            assert_eq!(
                plan_token(Elevation::Normal, kind, never_asked),
                TokenPlan::UseAsIs
            );
        }
    }

    #[test]
    fn elevated_command_of_a_limited_admin_uses_the_linked_token() {
        assert_eq!(
            plan_token(Elevation::Elevated, ElevationType::Limited, never_asked),
            TokenPlan::UseLinkedToken
        );
    }

    #[test]
    fn elevated_command_with_full_token_is_left_alone() {
        assert_eq!(
            plan_token(Elevation::Elevated, ElevationType::Full, never_asked),
            TokenPlan::UseAsIs
        );
    }

    #[test]
    fn elevated_command_of_a_default_non_admin_warns() {
        assert_eq!(
            plan_token(Elevation::Elevated, ElevationType::Default, || false),
            TokenPlan::WarnNotAdministratorThenUseAsIs
        );
    }

    #[test]
    fn elevated_command_of_a_default_admin_is_left_alone() {
        assert_eq!(
            plan_token(Elevation::Elevated, ElevationType::Default, || true),
            TokenPlan::UseAsIs
        );
    }

    #[test]
    fn token_elevation_types_map_to_the_plan_input() {
        assert_eq!(
            ElevationType::from(TokenElevationTypeDefault),
            ElevationType::Default
        );
        assert_eq!(
            ElevationType::from(TokenElevationTypeFull),
            ElevationType::Full
        );
        assert_eq!(
            ElevationType::from(TokenElevationTypeLimited),
            ElevationType::Limited
        );
        assert_eq!(
            ElevationType::from(TOKEN_ELEVATION_TYPE(99)),
            ElevationType::Unknown
        );
    }

    #[test]
    fn restoring_the_predefined_keys_without_a_token_succeeds() {
        assert!(override_per_user_predefined_keys(None));
    }

    #[test]
    fn system_check_answers_without_panicking() {
        let _ = is_running_as_system();
    }
}
