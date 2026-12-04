use std::collections::HashSet;
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use thiserror::Error;
use tracing::{debug, error, info, warn};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_MORE_DATA, HANDLE, HANDLE_FLAG_INHERIT, HWND, LPARAM,
    SetHandleInformation, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_BASIC_PROCESS_ID_LIST,
    JobObjectBasicAccountingInformation, JobObjectBasicProcessIdList, QueryInformationJobObject,
    TerminateJobObject,
};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT,
    CreateProcessAsUserW, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess, INFINITE,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcessToken,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, SendNotifyMessageW, WM_CLOSE,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

use crate::command::resolve_command_string;
use crate::env::Environment;
use crate::user_session::{self, Elevation, UserToken};

const STILL_ACTIVE: u32 = 259;
const TOKEN_QUERY_AND_DUPLICATE: u32 = 0x0008 | 0x0002;
const PROC_THREAD_ATTRIBUTE_INPUT: usize = 0x0002_0000;
const JOB_LIST_ATTRIBUTE_NUMBER: usize = 13;
const PROC_THREAD_ATTRIBUTE_JOB_LIST: usize =
    (JOB_LIST_ATTRIBUTE_NUMBER & 0x0000_FFFF) | PROC_THREAD_ATTRIBUTE_INPUT;
const TERMINATE_EXIT_CODE: u32 = 1;

pub(crate) static LAUNCH_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum RunError {
    #[error("Invalid argument")]
    InvalidArgument,
    #[error("Permission denied")]
    PermissionDenied,
    #[error("Not enough space")]
    NotEnoughSpace,
}

#[derive(Debug)]
pub struct Child {
    process: OwnedHandle,
    pid: u32,
}

impl Child {
    pub fn id(&self) -> u32 {
        self.pid
    }

    fn raw(&self) -> HANDLE {
        HANDLE(self.process.as_raw_handle())
    }

    pub fn running(&self) -> bool {
        unsafe { WaitForSingleObject(self.raw(), 0) == WAIT_TIMEOUT }
    }

    pub fn wait(&self) {
        unsafe {
            WaitForSingleObject(self.raw(), INFINITE);
        }
    }

    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        let millis: u32 = u32::try_from(timeout.as_millis()).unwrap_or(INFINITE);
        unsafe { WaitForSingleObject(self.raw(), millis) != WAIT_TIMEOUT }
    }

    pub fn exit_code(&self) -> Option<i32> {
        let mut code: u32 = 0;
        let queried = unsafe { GetExitCodeProcess(self.raw(), &mut code) };
        if queried.is_err() || code == STILL_ACTIVE {
            return None;
        }
        Some(code as i32)
    }
}

#[derive(Debug)]
pub struct Job {
    handle: OwnedHandle,
}

impl Job {
    pub fn new() -> Result<Self, windows::core::Error> {
        let handle = unsafe { CreateJobObjectW(None, PCWSTR::null()) }?;
        Ok(Self {
            handle: unsafe { OwnedHandle::from_raw_handle(handle.0) },
        })
    }

    fn raw(&self) -> HANDLE {
        HANDLE(self.handle.as_raw_handle())
    }

    pub fn running(&self) -> bool {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let queried = unsafe {
            QueryInformationJobObject(
                Some(self.raw()),
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast::<c_void>(),
                std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )
        };
        match queried {
            Ok(()) => info.ActiveProcesses != 0,
            Err(err) => {
                error!(
                    "Failed to get job accounting info: {}",
                    err.code().0 & 0xFFFF
                );
                false
            }
        }
    }

    pub fn request_exit(&self) -> bool {
        let mut required_length = std::mem::size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() as u32;
        let mut buffer: Vec<usize> = vec![0; (required_length as usize).div_ceil(8)];
        loop {
            let queried = unsafe {
                QueryInformationJobObject(
                    Some(self.raw()),
                    JobObjectBasicProcessIdList,
                    buffer.as_mut_ptr().cast::<c_void>(),
                    required_length,
                    Some(&mut required_length),
                )
            };
            match queried {
                Ok(()) => break,
                Err(err) if err.code() == ERROR_MORE_DATA.to_hresult() => {
                    buffer = vec![0; (required_length as usize).div_ceil(8)];
                }
                Err(err) => {
                    warn!(
                        "Failed to enumerate processes in group: {}",
                        err.code().0 & 0xFFFF
                    );
                    return false;
                }
            }
        }

        let list = unsafe { &*(buffer.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>()) };
        if list.NumberOfProcessIdsInList == 0 {
            return true;
        }

        let mut context = EnumWindowContext {
            process_ids: HashSet::new(),
            requested_exit: false,
        };
        let ids = unsafe {
            std::slice::from_raw_parts(
                list.ProcessIdList.as_ptr(),
                list.NumberOfProcessIdsInList as usize,
            )
        };
        for id in ids {
            context.process_ids.insert(*id as u32);
        }

        let _ = unsafe {
            EnumWindows(
                Some(enum_windows_callback),
                LPARAM((&mut context as *mut EnumWindowContext) as isize),
            )
        };
        context.requested_exit
    }

    pub fn terminate(&self) {
        let _ = unsafe { TerminateJobObject(self.raw(), TERMINATE_EXIT_CODE) };
    }
}

struct EnumWindowContext {
    process_ids: HashSet<u32>,
    requested_exit: bool,
}

unsafe extern "system" fn enum_windows_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let context = unsafe { &mut *(lparam.0 as *mut EnumWindowContext) };
    let mut process_id: u32 = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
    if thread_id == 0 {
        return BOOL(1);
    }

    if context.process_ids.contains(&process_id) {
        match unsafe { SendNotifyMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) } {
            Ok(()) => {
                debug!("Sent WM_CLOSE to PID: {}", process_id);
                context.requested_exit = true;
            }
            Err(err) => {
                warn!(
                    "Failed to send WM_CLOSE to PID [{}]: {}",
                    process_id,
                    err.code().0 & 0xFFFF
                );
            }
        }
    }
    BOOL(1)
}

fn to_wide_null(text: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    wide
}

fn create_environment_block(env: &Environment) -> Vec<u16> {
    let mut block: Vec<u16> = Vec::new();
    for (name, value) in env.iter() {
        block.extend(name.encode_utf16());
        block.push(u16::from(b'='));
        block.extend(value.encode_utf16());
        block.push(0);
    }
    block.push(0);
    block
}

fn merge_user_environment_block(env: &mut Environment, token: HANDLE) -> bool {
    let mut block: *mut c_void = std::ptr::null_mut();
    if unsafe { CreateEnvironmentBlock(&mut block, Some(token), false) }.is_err() {
        return false;
    }

    let mut cursor = block.cast::<u16>();
    loop {
        let mut length = 0usize;
        while unsafe { *cursor.add(length) } != 0 {
            length += 1;
        }
        if length == 0 {
            break;
        }
        let entry = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(cursor, length) });
        cursor = unsafe { cursor.add(length + 1) };

        let (env_name, env_val) = match entry.find('=') {
            Some(position) => (&entry[..position], &entry[position + 1..]),
            None => (entry.as_str(), entry.as_str()),
        };
        let existing_name = env.find_name(env_name).map(str::to_string);
        let env_name = existing_name.unwrap_or_else(|| env_name.to_string());

        if env_name.eq_ignore_ascii_case("PATH") {
            let merged = format!("{};{}", env_val, env.get_or_empty(&env_name));
            env.set(&env_name, merged);
        } else {
            env.set(&env_name, env_val);
        }
    }

    let _ = unsafe { DestroyEnvironmentBlock(block) };
    true
}

struct AttributeList {
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    storage: Vec<u8>,
}

impl AttributeList {
    fn new(attribute_count: u32) -> Result<Self, RunError> {
        let mut size: usize = 0;
        let _ =
            unsafe { InitializeProcThreadAttributeList(None, attribute_count, None, &mut size) };
        let mut storage: Vec<u8> = vec![0; size];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast::<c_void>());
        if unsafe {
            InitializeProcThreadAttributeList(Some(list), attribute_count, None, &mut size)
        }
        .is_err()
        {
            return Err(RunError::NotEnoughSpace);
        }
        Ok(Self { list, storage })
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.list) };
        let _ = self.storage.len();
    }
}

fn process_path_variable_name() -> String {
    Environment::from_process()
        .find_name("PATH")
        .map(str::to_string)
        .unwrap_or_else(|| "PATH".to_string())
}

fn set_process_variable(name: &str, value: Option<&str>) {
    let wide_name = to_wide_null(name);
    match value {
        Some(text) => {
            let wide_value = to_wide_null(text);
            let _ = unsafe {
                windows::Win32::System::Environment::SetEnvironmentVariableW(
                    PCWSTR(wide_name.as_ptr()),
                    PCWSTR(wide_value.as_ptr()),
                )
            };
        }
        None => {
            let _ = unsafe {
                windows::Win32::System::Environment::SetEnvironmentVariableW(
                    PCWSTR(wide_name.as_ptr()),
                    PCWSTR::null(),
                )
            };
        }
    }
}

struct PathRestore {
    name: String,
    old_value: String,
}

impl Drop for PathRestore {
    fn drop(&mut self) {
        if self.old_value.is_empty() {
            set_process_variable(&self.name, None);
        } else {
            set_process_variable(&self.name, Some(&self.old_value));
        }
    }
}

fn create_process(
    user_token: Option<&UserToken>,
    cmd: &str,
    start_dir: &str,
    env: &Environment,
    startup_info: &STARTUPINFOEXW,
    mut creation_flags: u32,
) -> windows::core::Result<PROCESS_INFORMATION> {
    let env_block = create_environment_block(env);
    let resolved = resolve_command_string(cmd, start_dir, user_token, &mut creation_flags);
    let wide_dir = to_wide_null(start_dir);
    let inherit = startup_info.StartupInfo.dwFlags.0 & STARTF_USESTDHANDLES.0 != 0;

    let attempt = |flags: u32| -> windows::core::Result<PROCESS_INFORMATION> {
        let mut wide_command = to_wide_null(&resolved);
        let mut process_info = PROCESS_INFORMATION::default();
        let directory = if start_dir.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(wide_dir.as_ptr())
        };
        match user_token {
            Some(token) => unsafe {
                CreateProcessAsUserW(
                    Some(token.raw()),
                    PCWSTR::null(),
                    Some(PWSTR(wide_command.as_mut_ptr())),
                    None,
                    None,
                    inherit,
                    PROCESS_CREATION_FLAGS(flags),
                    Some(env_block.as_ptr().cast::<c_void>()),
                    directory,
                    &startup_info.StartupInfo,
                    &mut process_info,
                )?;
            },
            None => unsafe {
                CreateProcessW(
                    PCWSTR::null(),
                    Some(PWSTR(wide_command.as_mut_ptr())),
                    None,
                    None,
                    inherit,
                    PROCESS_CREATION_FLAGS(flags),
                    Some(env_block.as_ptr().cast::<c_void>()),
                    directory,
                    &startup_info.StartupInfo,
                    &mut process_info,
                )?;
            },
        }
        Ok(process_info)
    };

    let created = attempt(creation_flags | CREATE_BREAKAWAY_FROM_JOB.0);
    if let Err(err) = &created
        && err.code() == ERROR_ACCESS_DENIED.to_hresult()
    {
        debug!("CREATE_BREAKAWAY_FROM_JOB was denied by the parent job, launching without it");
        return attempt(creation_flags);
    }
    created
}

pub fn run_command(
    cmd: &str,
    working_dir: &Path,
    env: &Environment,
    log_file: Option<&File>,
    job: Option<&Job>,
    interactive: bool,
    elevation: Elevation,
) -> Result<Child, RunError> {
    let _guard = LAUNCH_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let start_dir = working_dir.to_string_lossy().into_owned();
    let mut cloned_env = env.clone();

    let mut job_handle: HANDLE = job.map(Job::raw).unwrap_or_default();
    let attribute_list = AttributeList::new(2)?;

    let mut startup_info = STARTUPINFOEXW::default();
    startup_info.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    startup_info.lpAttributeList = attribute_list.list;

    if let Some(file) = log_file {
        let log_handle = HANDLE(file.as_raw_handle());
        let _ =
            unsafe { SetHandleInformation(log_handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) };
        startup_info.StartupInfo.dwFlags |= STARTF_USESTDHANDLES;
        startup_info.StartupInfo.hStdInput = HANDLE::default();
        startup_info.StartupInfo.hStdOutput = log_handle;
        startup_info.StartupInfo.hStdError = log_handle;

        let _ = unsafe {
            UpdateProcThreadAttribute(
                attribute_list.list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                Some((&startup_info.StartupInfo.hStdOutput as *const HANDLE).cast::<c_void>()),
                std::mem::size_of::<HANDLE>(),
                None,
                None,
            )
        };
    }

    if job.is_some() {
        let _ = unsafe {
            UpdateProcThreadAttribute(
                attribute_list.list,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST,
                Some(
                    (&mut job_handle as *mut HANDLE)
                        .cast::<c_void>()
                        .cast_const(),
                ),
                std::mem::size_of::<HANDLE>(),
                None,
                None,
            )
        };
    }

    let mut creation_flags = EXTENDED_STARTUPINFO_PRESENT.0 | CREATE_UNICODE_ENVIRONMENT.0;
    creation_flags |= if interactive {
        CREATE_NEW_CONSOLE.0
    } else {
        CREATE_NO_WINDOW.0
    };

    let path_name = process_path_variable_name();
    let old_path_value = std::env::var(&path_name).unwrap_or_default();
    set_process_variable(&path_name, Some(&format!("{start_dir};{old_path_value}")));
    let _restore_path = PathRestore {
        name: path_name,
        old_value: old_path_value,
    };

    let created = if user_session::is_running_as_system() {
        let Some(user_token) = user_session::retrieve_users_token(elevation) else {
            return Err(RunError::PermissionDenied);
        };
        if !merge_user_environment_block(&mut cloned_env, user_token.raw()) {
            return Err(RunError::NotEnoughSpace);
        }
        let mut created: Option<windows::core::Result<PROCESS_INFORMATION>> = None;
        user_session::impersonate_current_user(&user_token, || {
            created = Some(create_process(
                Some(&user_token),
                cmd,
                &start_dir,
                &cloned_env,
                &startup_info,
                creation_flags,
            ));
        })?;
        created.expect("the impersonation callback ran")
    } else {
        let mut process_token = HANDLE::default();
        let opened = unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                windows::Win32::Security::TOKEN_ACCESS_MASK(TOKEN_QUERY_AND_DUPLICATE),
                &mut process_token,
            )
        };
        if opened.is_err() {
            return Err(RunError::PermissionDenied);
        }
        let merged = merge_user_environment_block(&mut cloned_env, process_token);
        let _ = unsafe { CloseHandle(process_token) };
        if !merged {
            return Err(RunError::NotEnoughSpace);
        }
        create_process(
            None,
            cmd,
            &start_dir,
            &cloned_env,
            &startup_info,
            creation_flags,
        )
    };

    match created {
        Ok(process_info) => {
            let _ = unsafe { CloseHandle(process_info.hThread) };
            let child = Child {
                process: unsafe {
                    OwnedHandle::from_raw_handle(process_info.hProcess.0 as RawHandle)
                },
                pid: process_info.dwProcessId,
            };
            info!("{} running with PID {}", cmd, child.id());
            Ok(child)
        }
        Err(err) => {
            error!("Failed to launch process: {}", err.code().0 & 0xFFFF);
            Err(RunError::InvalidArgument)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn run_hidden(command: &str, job: Option<&Job>) -> Child {
        run_command(
            command,
            Path::new("C:\\Windows\\System32"),
            &Environment::from_process(),
            None,
            job,
            false,
            Elevation::Normal,
        )
        .expect("launch")
    }

    #[test]
    fn short_command_exits_with_zero() {
        let child = run_hidden("cmd /c exit 0", None);
        child.wait();
        assert_eq!(child.exit_code(), Some(0));
        assert!(!child.running());
    }

    #[test]
    fn exit_code_is_reported() {
        let child = run_hidden("cmd /c exit 7", None);
        child.wait();
        assert_eq!(child.exit_code(), Some(7));
    }

    #[test]
    fn job_tracks_and_terminates_processes() {
        let job = Job::new().expect("job");
        assert!(!job.running());
        let child = run_hidden("cmd /c ping -n 30 127.0.0.1 >nul", Some(&job));
        assert!(job.running());
        assert!(child.running());
        job.terminate();
        let deadline = Instant::now() + Duration::from_secs(5);
        while job.running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!job.running());
        child.wait();
        assert!(!child.running());
        assert_eq!(child.exit_code(), Some(TERMINATE_EXIT_CODE as i32));
    }

    #[test]
    fn request_exit_on_windowless_group_reports_no_window() {
        let job = Job::new().expect("job");
        let child = run_hidden("cmd /c ping -n 30 127.0.0.1 >nul", Some(&job));
        assert!(!job.request_exit());
        job.terminate();
        child.wait();
    }

    #[test]
    fn request_exit_on_empty_group_is_success() {
        let job = Job::new().expect("job");
        assert!(job.request_exit());
    }

    #[test]
    fn environment_block_is_double_null_terminated() {
        let mut env = Environment::new();
        env.set("A", "1");
        env.set("B", "2");
        let block = create_environment_block(&env);
        let text: String = String::from_utf16_lossy(&block);
        assert_eq!(text, "A=1\0B=2\0\0");
    }

    #[test]
    fn launch_failure_is_reported() {
        let result = run_command(
            "C:\\definitely\\missing\\binary.exe",
            Path::new("C:\\Windows"),
            &Environment::from_process(),
            None,
            None,
            false,
            Elevation::Normal,
        );
        assert_eq!(result.err(), Some(RunError::InvalidArgument));
    }

    #[test]
    fn output_goes_to_the_log_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("out.log");
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .expect("log");
        let child = run_command(
            "cmd /c echo hello-winsys",
            Path::new("C:\\Windows\\System32"),
            &Environment::from_process(),
            Some(&file),
            None,
            false,
            Elevation::Normal,
        )
        .expect("launch");
        child.wait();
        let text = std::fs::read_to_string(&path).expect("read log");
        assert!(text.contains("hello-winsys"), "{text}");
    }

    #[test]
    fn path_is_restored_after_launch() {
        let before = {
            let _guard = LAUNCH_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::env::var("PATH").unwrap_or_default()
        };
        let child = run_hidden("cmd /c exit 0", None);
        child.wait();
        let _guard = LAUNCH_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(std::env::var("PATH").unwrap_or_default(), before);
    }
}
