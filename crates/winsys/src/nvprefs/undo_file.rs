use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Authorization::{
    EXPLICIT_ACCESS_W, GRANT_ACCESS, GetSecurityInfo, SE_FILE_OBJECT, SetEntriesInAclW,
    SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_W,
};
use windows::Win32::Security::{
    ACL, AllocateAndInitializeSid, DACL_SECURITY_INFORMATION, FreeSid, NO_INHERITANCE,
    PSECURITY_DESCRIPTOR, PSID, SECURITY_NT_AUTHORITY,
};
use windows::Win32::Storage::FileSystem::{
    FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
};

use crate::nvprefs::log::error_message;
use crate::nvprefs::undo_data::UndoData;
use crate::user_session;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const DELETE: u32 = 0x0001_0000;
const STANDARD_RIGHTS_ALL: u32 = 0x001F_0000;
const MAX_UNDO_FILE_SIZE: u64 = 1024;
const SECURITY_BUILTIN_DOMAIN_RID: u32 = 0x20;
const DOMAIN_ALIAS_RID_USERS: u32 = 0x221;

pub(crate) fn relax_permissions(file: &File) -> u32 {
    let handle = HANDLE(file.as_raw_handle());
    let mut old_dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let status = unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut old_dacl),
            None,
            Some(&mut descriptor),
        )
    };
    if status != ERROR_SUCCESS {
        return status.0;
    }

    let mut users = PSID::default();
    let allocated = unsafe {
        AllocateAndInitializeSid(
            &SECURITY_NT_AUTHORITY,
            2,
            SECURITY_BUILTIN_DOMAIN_RID,
            DOMAIN_ALIAS_RID_USERS,
            0,
            0,
            0,
            0,
            0,
            0,
            &mut users,
        )
    };
    if let Err(err) = allocated {
        unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
        return (err.code().0 & 0xFFFF) as u32;
    }

    let access = EXPLICIT_ACCESS_W {
        grfAccessPermissions: GENERIC_READ | GENERIC_WRITE | DELETE,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            TrusteeForm: TRUSTEE_IS_SID,
            ptstrName: windows::core::PWSTR(users.0.cast()),
            ..Default::default()
        },
    };

    let mut new_dacl: *mut ACL = std::ptr::null_mut();
    let mut result =
        unsafe { SetEntriesInAclW(Some(&[access]), Some(old_dacl.cast_const()), &mut new_dacl) };
    if result == ERROR_SUCCESS {
        result = unsafe {
            SetSecurityInfo(
                handle,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(new_dacl.cast_const()),
                None,
            )
        };
    }

    unsafe {
        if !new_dacl.is_null() {
            LocalFree(Some(HLOCAL(new_dacl.cast())));
        }
        FreeSid(users);
        LocalFree(Some(HLOCAL(descriptor.0)));
    }
    if result == ERROR_SUCCESS { 0 } else { result.0 }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    NotFound,
    AccessDenied,
}

#[derive(Debug)]
pub struct UndoFile {
    file: Option<File>,
}

impl UndoFile {
    pub fn open_existing(path: &Path) -> Result<Self, OpenError> {
        let opened = OpenOptions::new()
            .access_mode(GENERIC_READ | DELETE)
            .share_mode(0)
            .open(path);
        match opened {
            Ok(file) => Ok(Self { file: Some(file) }),
            Err(err) => {
                let code = err.raw_os_error().unwrap_or(0) as u32;
                if code == ERROR_FILE_NOT_FOUND.0 || code == ERROR_PATH_NOT_FOUND.0 {
                    Err(OpenError::NotFound)
                } else {
                    Err(OpenError::AccessDenied)
                }
            }
        }
    }

    pub fn create_new(path: &Path) -> Option<Self> {
        let created = OpenOptions::new()
            .write(true)
            .create_new(true)
            .access_mode(GENERIC_WRITE | STANDARD_RIGHTS_ALL)
            .share_mode(0)
            .open(path);
        let file = created.ok()?;
        if user_session::is_running_as_system() && relax_permissions(&file) != 0 {
            error_message("Failed to relax permissions on undo file");
        }
        Some(Self { file: Some(file) })
    }

    pub fn delete_file(&mut self) -> bool {
        let Some(file) = &self.file else {
            return false;
        };

        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        let marked = unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileDispositionInfo,
                (&info as *const FILE_DISPOSITION_INFO).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if marked.is_ok() {
            self.file = None;
            true
        } else {
            false
        }
    }

    pub fn write_undo_data(&mut self, undo_data: &UndoData) -> bool {
        let Some(file) = &mut self.file else {
            return false;
        };

        let buffer = undo_data.write();

        if file.seek(SeekFrom::Start(0)).is_err() || file.set_len(0).is_err() {
            error_message("Couldn't clear undo file");
            return false;
        }

        if file.write_all(buffer.as_bytes()).is_err() {
            error_message("Couldn't write undo file");
            return false;
        }

        if file.sync_all().is_err() {
            error_message("Failed to flush undo file");
        }

        true
    }

    pub fn read_undo_data(&mut self) -> Option<UndoData> {
        let file = self.file.as_mut()?;

        let Ok(metadata) = file.metadata() else {
            error_message("Couldn't get undo file size");
            return None;
        };

        if metadata.len() > MAX_UNDO_FILE_SIZE {
            error_message("Undo file size is unexpectedly large, aborting");
            return None;
        }

        let mut buffer = vec![0u8; metadata.len() as usize];
        if file.read_exact(&mut buffer).is_err() {
            error_message("Couldn't read undo file");
            return None;
        }

        Some(UndoData::read(&buffer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relaxing_permissions_on_an_own_file_succeeds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = UndoFile::create_new(&dir.path().join("undo.json")).expect("create");
        let inner = file.file.as_ref().expect("open file");
        assert_eq!(relax_permissions(inner), 0);
    }

    fn sample() -> UndoData {
        let mut data = UndoData::new();
        data.set_opengl_swapchain(1, Some(2));
        data
    }

    #[test]
    fn create_write_close_open_read_delete() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nvprefs_undo.json");

        let mut created = UndoFile::create_new(&path).expect("create");
        assert!(created.write_undo_data(&sample()));
        assert!(created.write_undo_data(&sample()));
        drop(created);

        let mut reopened = UndoFile::open_existing(&path).expect("open");
        assert_eq!(reopened.read_undo_data(), Some(sample()));
        assert!(reopened.delete_file());
        assert!(!path.exists());
        assert!(!reopened.delete_file());
    }

    #[test]
    fn create_new_fails_if_file_exists() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("undo.json");
        let _first = UndoFile::create_new(&path).expect("create");
        assert!(UndoFile::create_new(&path).is_none());
    }

    #[test]
    fn open_existing_reports_missing_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            UndoFile::open_existing(&dir.path().join("missing.json")).err(),
            Some(OpenError::NotFound)
        );
        assert_eq!(
            UndoFile::open_existing(&dir.path().join("no-dir").join("missing.json")).err(),
            Some(OpenError::NotFound)
        );
    }

    #[test]
    fn locked_file_reports_access_denied() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("undo.json");
        let _owner = UndoFile::create_new(&path).expect("create");
        assert_eq!(
            UndoFile::open_existing(&path).err(),
            Some(OpenError::AccessDenied)
        );
    }

    #[test]
    fn oversized_file_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("big.json");
        std::fs::write(&path, vec![b'x'; 2048]).expect("write");
        let mut file = UndoFile::open_existing(&path).expect("open");
        assert_eq!(file.read_undo_data(), None);
    }

    #[test]
    fn corrupt_file_reads_as_empty_data() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("bad.json");
        std::fs::write(&path, b"{not json").expect("write");
        let mut file = UndoFile::open_existing(&path).expect("open");
        assert_eq!(file.read_undo_data(), Some(UndoData::default()));
    }

    #[test]
    fn file_is_locked_while_owned() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("undo.json");
        let owner = UndoFile::create_new(&path).expect("create");
        assert!(std::fs::read(&path).is_err());
        drop(owner);
        assert!(std::fs::read(&path).is_ok());
    }
}
