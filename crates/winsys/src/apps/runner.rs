use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use thiserror::Error;
use tracing::{error, info, warn};

use crate::apps::parse::{App, AppList, PrepCommand};
use crate::command::find_working_directory;
use crate::env::Environment;
use crate::process::{Child, Job, RunError, run_command};
use crate::user_session::Elevation;

const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;
const AUTO_DETACH_WINDOW: Duration = Duration::from_secs(5);
const APP_NOT_FOUND_CODE: i32 = 404;
const LAUNCH_FAILED_CODE: i32 = -1;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchInfo {
    pub client_name: String,
    pub width: i32,
    pub height: i32,
    pub fps: i32,
    pub enable_hdr: bool,
    pub gcmap: i32,
    pub host_audio: bool,
    pub enable_sops: bool,
    pub surround_info: i32,
    pub surround_params: String,
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum ExecuteError {
    #[error("app not found")]
    AppNotFound,
    #[error("app launch failed")]
    LaunchFailed,
}

impl ExecuteError {
    pub fn code(self) -> i32 {
        match self {
            Self::AppNotFound => APP_NOT_FOUND_CODE,
            Self::LaunchFailed => LAUNCH_FAILED_CODE,
        }
    }
}

type TerminateHook = Box<dyn FnMut() + Send>;

#[derive(Debug, Clone, Default)]
pub struct BusyState {
    depth: Arc<AtomicUsize>,
}

impl BusyState {
    pub fn is_busy(&self) -> bool {
        self.depth.load(Ordering::SeqCst) > 0
    }

    fn enter(&self) -> BusyGuard {
        self.depth.fetch_add(1, Ordering::SeqCst);
        BusyGuard {
            depth: Arc::clone(&self.depth),
        }
    }
}

struct BusyGuard {
    depth: Arc<AtomicUsize>,
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.depth.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct ProcessRunner {
    app_id: i32,
    env: Environment,
    apps: Vec<App>,
    app: App,
    app_launch_time: Option<Instant>,
    placebo: bool,
    process: Option<Child>,
    process_group: Option<Job>,
    pipe: Option<File>,
    prep_done: usize,
    terminate_hook: Option<TerminateHook>,
    busy: BusyState,
}

fn working_dir_for(app: &App, command: &str, env: &Environment) -> PathBuf {
    if app.working_dir.is_empty() {
        find_working_directory(command, env)
    } else {
        PathBuf::from(&app.working_dir)
    }
}

fn path_display(path: &std::path::Path) -> String {
    format!("{:?}", path.display().to_string())
}

fn wait_for_prep_command(
    child: Result<Child, RunError>,
    command: &str,
    allow_permission_denied: bool,
) -> bool {
    match child {
        Err(err) => {
            error!("Couldn't run [{}]: System: {}", command, err);
            allow_permission_denied && err == RunError::PermissionDenied
        }
        Ok(child) => {
            child.wait();
            let code = child.exit_code().unwrap_or(0);
            if code != 0 {
                error!("[{}] exited with code [{}]", command, code);
                return false;
            }
            true
        }
    }
}

fn undo_wait_limit(exit_timeout_seconds: i64) -> Duration {
    Duration::from_secs(u64::try_from(exit_timeout_seconds).unwrap_or(0))
}

fn terminate_process_group(child: Option<Child>, group: Option<Job>, exit_timeout_seconds: i64) {
    if let Some(group) = group
        && group.running()
    {
        let mut exit_timeout = exit_timeout_seconds;
        if exit_timeout > 0 {
            if group.request_exit() {
                info!(
                    "Successfully requested the app to exit. Waiting up to {} seconds for it to close.",
                    exit_timeout
                );
                while group.running() {
                    exit_timeout -= 1;
                    if exit_timeout < 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                }

                if exit_timeout < 0 {
                    warn!(
                        "App did not fully exit within the timeout. Terminating the app's remaining processes."
                    );
                } else {
                    info!("All app processes have successfully exited.");
                }
            } else {
                info!(
                    "App did not respond to a graceful termination request. Forcefully terminating the app's processes."
                );
            }
        } else {
            info!(
                "No graceful exit timeout was specified for this app. Forcefully terminating the app's processes."
            );
        }

        group.terminate();
    }
    drop(child);
}

impl ProcessRunner {
    pub fn new(list: AppList) -> Self {
        Self {
            app_id: 0,
            env: list.env,
            apps: list.apps,
            app: App::default(),
            app_launch_time: None,
            placebo: false,
            process: None,
            process_group: None,
            pipe: None,
            prep_done: 0,
            terminate_hook: None,
            busy: BusyState::default(),
        }
    }

    pub fn busy_state(&self) -> BusyState {
        self.busy.clone()
    }

    pub fn set_terminate_hook(&mut self, hook: impl FnMut() + Send + 'static) {
        self.terminate_hook = Some(Box::new(hook));
    }

    pub fn apps(&self) -> &[App] {
        &self.apps
    }

    pub fn env(&self) -> &Environment {
        &self.env
    }

    pub fn last_run_app_name(&self) -> &str {
        &self.app.name
    }

    pub fn update_apps_and_env(&mut self, other: AppList) {
        let mut new_env = other.env;
        if self.app_id > 0 || self.placebo {
            for (name, value) in self.env.iter() {
                if name.starts_with("SUNSHINE_APP_") || name.starts_with("SUNSHINE_CLIENT_") {
                    new_env.set(name, value);
                }
            }
        }
        self.env = new_env;
        self.apps = other.apps;
    }

    fn set_launch_environment(&mut self, app_id: i32, launch: &LaunchInfo) {
        self.env.set("SUNSHINE_APP_ID", app_id.to_string());
        self.env.set("SUNSHINE_APP_NAME", self.app.name.clone());
        self.env
            .set("SUNSHINE_CLIENT_NAME", launch.client_name.clone());
        self.env
            .set("SUNSHINE_CLIENT_WIDTH", launch.width.to_string());
        self.env
            .set("SUNSHINE_CLIENT_HEIGHT", launch.height.to_string());
        self.env.set("SUNSHINE_CLIENT_FPS", launch.fps.to_string());
        self.env.set(
            "SUNSHINE_CLIENT_HDR",
            if launch.enable_hdr { "true" } else { "false" },
        );
        self.env
            .set("SUNSHINE_CLIENT_GCMAP", launch.gcmap.to_string());
        self.env.set(
            "SUNSHINE_CLIENT_HOST_AUDIO",
            if launch.host_audio { "true" } else { "false" },
        );
        self.env.set(
            "SUNSHINE_CLIENT_ENABLE_SOPS",
            if launch.enable_sops { "true" } else { "false" },
        );
        let channel_count = launch.surround_info & 65535;
        match channel_count {
            2 => self.env.set("SUNSHINE_CLIENT_AUDIO_CONFIGURATION", "2.0"),
            6 => self.env.set("SUNSHINE_CLIENT_AUDIO_CONFIGURATION", "5.1"),
            8 => self.env.set("SUNSHINE_CLIENT_AUDIO_CONFIGURATION", "7.1"),
            _ => {}
        }
        self.env.set(
            "SUNSHINE_CLIENT_AUDIO_SURROUND_PARAMS",
            launch.surround_params.clone(),
        );
    }

    pub fn execute(&mut self, app_id: i32, launch: &LaunchInfo) -> Result<(), ExecuteError> {
        let _busy = self.busy.enter();
        self.terminate();

        let wanted = app_id.to_string();
        let Some(found) = self.apps.iter().find(|app| app.id == wanted).cloned() else {
            error!("Couldn't find app with ID [{}]", app_id);
            return Err(ExecuteError::AppNotFound);
        };

        self.app_id = app_id;
        self.app = found;
        self.prep_done = 0;

        self.set_launch_environment(app_id, launch);

        if !self.app.output.is_empty() && self.app.output != "null" {
            self.pipe = OpenOptions::new()
                .append(true)
                .create(true)
                .share_mode(FILE_SHARE_READ_WRITE)
                .open(&self.app.output)
                .ok();
        }

        match self.launch_sequence() {
            Ok(()) => {
                self.app_launch_time = Some(Instant::now());
                Ok(())
            }
            Err(err) => {
                self.terminate();
                Err(err)
            }
        }
    }

    fn launch_sequence(&mut self) -> Result<(), ExecuteError> {
        let prep_cmds: Vec<PrepCommand> = self.app.prep_cmds.clone();
        for cmd in &prep_cmds {
            if cmd.do_cmd.is_empty() {
                self.prep_done += 1;
                continue;
            }

            let command = cmd.do_cmd.clone();
            let working_dir = working_dir_for(&self.app, &command, &self.env);
            info!("Executing Do Cmd: [{}]", command);
            let child = run_command(
                &command,
                &working_dir,
                &self.env,
                self.pipe.as_ref(),
                None,
                true,
                Elevation::from(cmd.elevated),
            );

            if !wait_for_prep_command(child, &command, self.app.cmd.is_empty()) {
                return Err(ExecuteError::LaunchFailed);
            }
            self.prep_done += 1;
        }

        let detached: Vec<String> = self.app.detached.clone();
        for command in &detached {
            let working_dir = working_dir_for(&self.app, command, &self.env);
            info!("Spawning [{}] in [{}]", command, path_display(&working_dir));
            match run_command(
                command,
                &working_dir,
                &self.env,
                self.pipe.as_ref(),
                None,
                true,
                Elevation::from(self.app.elevated),
            ) {
                Ok(child) => drop(child),
                Err(err) => warn!("Couldn't spawn [{}]: System: {}", command, err),
            }
        }

        if self.app.cmd.is_empty() {
            info!("Executing [Desktop]");
            self.placebo = true;
        } else {
            let command = self.app.cmd.clone();
            let working_dir = working_dir_for(&self.app, &command, &self.env);
            info!(
                "Executing: [{}] in [{}]",
                command,
                path_display(&working_dir)
            );
            let job = Job::new().map_err(|err| {
                error!("Couldn't create job object: {}", err);
                ExecuteError::LaunchFailed
            })?;
            match run_command(
                &command,
                &working_dir,
                &self.env,
                self.pipe.as_ref(),
                Some(&job),
                true,
                Elevation::from(self.app.elevated),
            ) {
                Ok(child) => {
                    self.process = Some(child);
                    self.process_group = Some(job);
                }
                Err(err) => {
                    warn!("Couldn't run [{}]: System: {}", command, err);
                    return Err(ExecuteError::LaunchFailed);
                }
            }
        }
        Ok(())
    }

    pub fn running(&mut self) -> i32 {
        if self.placebo {
            return self.app_id;
        }

        let Some(process) = self.process.as_ref() else {
            return 0;
        };
        let process_running = process.running();
        let exit_code = process.exit_code();

        let group_running =
            self.app.wait_all && self.process_group.as_ref().is_some_and(Job::running);
        if group_running || process_running {
            return self.app_id;
        } else if self.app.auto_detach
            && exit_code == Some(0)
            && self
                .app_launch_time
                .is_some_and(|launch| launch.elapsed() < AUTO_DETACH_WINDOW)
        {
            info!(
                "App exited gracefully within 5 seconds of launch. Treating the app as a detached command."
            );
            info!(
                "Adjust this behavior in the Applications tab or apps.json if this is not what you want."
            );
            self.placebo = true;
            return self.app_id;
        }

        info!("App exited with code [{}]", exit_code.unwrap_or(-1));
        self.terminate();
        0
    }

    pub fn terminate(&mut self) {
        let _busy = self.busy.enter();
        if let Some(hook) = self.terminate_hook.as_mut() {
            hook();
        }
        self.placebo = false;
        terminate_process_group(
            self.process.take(),
            self.process_group.take(),
            self.app.exit_timeout_seconds,
        );

        let prep_cmds: Vec<PrepCommand> = self.app.prep_cmds.clone();
        while self.prep_done > 0 {
            let cmd = &prep_cmds[self.prep_done - 1];
            self.prep_done -= 1;

            if cmd.undo_cmd.is_empty() {
                continue;
            }

            let command = cmd.undo_cmd.clone();
            let working_dir = working_dir_for(&self.app, &command, &self.env);
            info!("Executing Undo Cmd: [{}]", command);
            match run_command(
                &command,
                &working_dir,
                &self.env,
                self.pipe.as_ref(),
                None,
                true,
                Elevation::from(cmd.elevated),
            ) {
                Err(err) => warn!("System: {}", err),
                Ok(child) => {
                    let limit = undo_wait_limit(self.app.exit_timeout_seconds);
                    if child.wait_timeout(limit) {
                        let code = child.exit_code().unwrap_or(0);
                        if code != 0 {
                            warn!("Return code [{}]", code);
                        }
                    } else {
                        warn!(
                            "[{}] is still running after {} seconds, leaving it running",
                            command,
                            limit.as_secs()
                        );
                    }
                }
            }
        }

        self.pipe = None;
        self.app_id = -1;
    }
}

impl Drop for ProcessRunner {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};

    use super::*;

    fn list_from(value: &Value) -> AppList {
        AppList::parse_with_env(
            value,
            Environment::from_process(),
            &[],
            std::path::Path::new("assets"),
        )
        .expect("parse")
    }

    fn runner_for(app: Value) -> (ProcessRunner, i32) {
        let list = list_from(&json!({"env": {}, "apps": [app]}));
        let id: i32 = list.apps[0].id.parse().expect("numeric id");
        (ProcessRunner::new(list), id)
    }

    fn wait_until_stopped(runner: &mut ProcessRunner, seconds: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline {
            if runner.running() == 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    #[test]
    fn unknown_app_is_404() {
        let (mut runner, _) = runner_for(json!({"name": "A", "cmd": "cmd /c exit 0"}));
        let result = runner.execute(1, &LaunchInfo::default());
        assert_eq!(result, Err(ExecuteError::AppNotFound));
        assert_eq!(result.unwrap_err().code(), 404);
    }

    #[test]
    fn desktop_app_is_a_placebo() {
        let (mut runner, id) = runner_for(json!({"name": "Desktop"}));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        assert_eq!(runner.running(), id);
        assert_eq!(runner.last_run_app_name(), "Desktop");
        runner.terminate();
        assert_eq!(runner.running(), 0);
    }

    #[test]
    fn launch_environment_variables_are_set() {
        let (mut runner, id) = runner_for(json!({"name": "Desktop"}));
        let launch = LaunchInfo {
            client_name: "Tab".into(),
            width: 2560,
            height: 1600,
            fps: 120,
            enable_hdr: true,
            gcmap: 3,
            host_audio: false,
            enable_sops: true,
            surround_info: 0x0003_0006,
            surround_params: "params".into(),
        };
        runner.execute(id, &launch).expect("execute");
        let env = runner.env();
        assert_eq!(env.get("SUNSHINE_APP_ID"), Some(id.to_string().as_str()));
        assert_eq!(env.get("SUNSHINE_APP_NAME"), Some("Desktop"));
        assert_eq!(env.get("SUNSHINE_CLIENT_NAME"), Some("Tab"));
        assert_eq!(env.get("SUNSHINE_CLIENT_WIDTH"), Some("2560"));
        assert_eq!(env.get("SUNSHINE_CLIENT_HEIGHT"), Some("1600"));
        assert_eq!(env.get("SUNSHINE_CLIENT_FPS"), Some("120"));
        assert_eq!(env.get("SUNSHINE_CLIENT_HDR"), Some("true"));
        assert_eq!(env.get("SUNSHINE_CLIENT_GCMAP"), Some("3"));
        assert_eq!(env.get("SUNSHINE_CLIENT_HOST_AUDIO"), Some("false"));
        assert_eq!(env.get("SUNSHINE_CLIENT_ENABLE_SOPS"), Some("true"));
        assert_eq!(env.get("SUNSHINE_CLIENT_AUDIO_CONFIGURATION"), Some("5.1"));
        assert_eq!(
            env.get("SUNSHINE_CLIENT_AUDIO_SURROUND_PARAMS"),
            Some("params")
        );
        runner.terminate();
    }

    #[test]
    fn prep_commands_run_in_order_and_undo_in_reverse() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("order.txt");
        let log_text = log.to_str().expect("utf8").to_string();
        let (mut runner, id) = runner_for(json!({
            "name": "Ordered",
            "prep-cmd": [
                {"do": format!("cmd /c echo do1>>\"{log_text}\""), "undo": format!("cmd /c echo undo1>>\"{log_text}\"")},
                {"do": "", "undo": format!("cmd /c echo undo2>>\"{log_text}\"")},
                {"do": format!("cmd /c echo do3>>\"{log_text}\""), "undo": ""}
            ]
        }));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        runner.terminate();
        let text = std::fs::read_to_string(&log).expect("log");
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        assert_eq!(lines, vec!["do1", "do3", "undo2", "undo1"]);
    }

    #[test]
    fn failing_prep_command_aborts_and_undoes_earlier_ones() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("fail.txt");
        let log_text = log.to_str().expect("utf8").to_string();
        let (mut runner, id) = runner_for(json!({
            "name": "Failing",
            "cmd": "cmd /c exit 0",
            "prep-cmd": [
                {"do": "cmd /c exit 0", "undo": format!("cmd /c echo undo-first>>\"{log_text}\"")},
                {"do": "cmd /c exit 3", "undo": format!("cmd /c echo undo-failed>>\"{log_text}\"")}
            ]
        }));
        let result = runner.execute(id, &LaunchInfo::default());
        assert_eq!(result, Err(ExecuteError::LaunchFailed));
        assert_eq!(result.unwrap_err().code(), -1);
        let text = std::fs::read_to_string(&log).expect("log");
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        assert_eq!(lines, vec!["undo-first"]);
        assert_eq!(runner.running(), 0);
    }

    #[test]
    fn short_app_runs_and_is_terminated() {
        let (mut runner, id) = runner_for(json!({
            "name": "Short",
            "cmd": "cmd /c ping -n 30 127.0.0.1 >nul",
            "exit-timeout": 0
        }));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        assert_eq!(runner.running(), id);
        runner.terminate();
        assert_eq!(runner.running(), 0);
    }

    #[test]
    fn app_exiting_with_error_stops_the_session() {
        let (mut runner, id) = runner_for(json!({
            "name": "Fails",
            "cmd": "cmd /c exit 4",
            "auto-detach": true
        }));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        assert!(wait_until_stopped(&mut runner, 10));
    }

    #[test]
    fn quick_clean_exit_is_auto_detached() {
        let (mut runner, id) = runner_for(json!({
            "name": "Quick",
            "cmd": "cmd /c exit 0",
            "wait-all": false
        }));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(runner.running(), id);
        runner.terminate();
        assert_eq!(runner.running(), 0);
    }

    #[test]
    fn clean_exit_without_auto_detach_stops() {
        let (mut runner, id) = runner_for(json!({
            "name": "Quick2",
            "cmd": "cmd /c exit 0",
            "wait-all": false,
            "auto-detach": false
        }));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        assert!(wait_until_stopped(&mut runner, 10));
    }

    #[test]
    fn short_ping_app_finishes_on_its_own() {
        let (mut runner, id) = runner_for(json!({
            "name": "Ping",
            "cmd": "cmd /c ping -n 2 127.0.0.1 >nul",
            "auto-detach": false
        }));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        assert!(wait_until_stopped(&mut runner, 15));
    }

    #[test]
    fn detached_commands_do_not_block() {
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = dir.path().join("detached.txt");
        let marker_text = marker.to_str().expect("utf8").to_string();
        let (mut runner, id) = runner_for(json!({
            "name": "Detached",
            "detached": [format!("cmd /c echo spawned>\"{marker_text}\"")]
        }));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(marker.exists());
        runner.terminate();
    }

    #[test]
    fn output_file_receives_child_output() {
        let dir = tempfile::tempdir().expect("tempdir");
        let output = dir.path().join("app.log");
        let (mut runner, id) = runner_for(json!({
            "name": "Logged",
            "cmd": "cmd /c echo from-the-app",
            "output": output.to_str().expect("utf8"),
            "auto-detach": false
        }));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        assert!(wait_until_stopped(&mut runner, 10));
        let text = std::fs::read_to_string(&output).expect("log");
        assert!(text.contains("from-the-app"), "{text}");
    }

    #[test]
    fn an_undo_command_that_keeps_running_is_left_after_the_exit_timeout() {
        let (mut runner, id) = runner_for(json!({
            "name": "StuckUndo",
            "exit-timeout": 1,
            "prep-cmd": [{"do": "", "undo": "cmd /c ping -n 8 127.0.0.1 >nul"}]
        }));
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        let started = Instant::now();
        runner.terminate();
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_millis(900), "{elapsed:?}");
        assert!(elapsed < Duration::from_secs(4), "{elapsed:?}");
        assert_eq!(runner.running(), 0);
    }

    #[test]
    fn the_runner_is_busy_only_while_it_terminates() {
        let (mut runner, id) = runner_for(json!({
            "name": "SlowUndo",
            "exit-timeout": 2,
            "prep-cmd": [{"do": "", "undo": "cmd /c ping -n 8 127.0.0.1 >nul"}]
        }));
        let busy = runner.busy_state();
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        assert!(!busy.is_busy());
        let shared = Arc::new(Mutex::new(runner));
        let worker = {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || shared.lock().expect("runner lock").terminate())
        };
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut seen_busy = false;
        while Instant::now() < deadline && !seen_busy {
            seen_busy = busy.is_busy();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(seen_busy, "terminate never marked the runner busy");
        worker.join().expect("terminate thread");
        assert!(!busy.is_busy());
    }

    #[test]
    fn terminate_hook_runs() {
        let (mut runner, id) = runner_for(json!({"name": "Desktop"}));
        let calls = Arc::new(Mutex::new(0));
        let counter = Arc::clone(&calls);
        runner.set_terminate_hook(move || {
            *counter.lock().expect("lock") += 1;
        });
        runner.execute(id, &LaunchInfo::default()).expect("execute");
        let after_execute = *calls.lock().expect("lock");
        runner.terminate();
        assert_eq!(*calls.lock().expect("lock"), after_execute + 1);
    }

    #[test]
    fn update_preserves_session_variables_while_running() {
        let (mut runner, id) = runner_for(json!({"name": "Desktop"}));
        runner
            .execute(
                id,
                &LaunchInfo {
                    width: 1920,
                    ..LaunchInfo::default()
                },
            )
            .expect("execute");
        let replacement = list_from(&json!({"env": {"X": "1"}, "apps": [{"name": "Other"}]}));
        runner.update_apps_and_env(replacement);
        assert_eq!(runner.env().get("SUNSHINE_CLIENT_WIDTH"), Some("1920"));
        assert_eq!(runner.env().get("X"), Some("1"));
        assert_eq!(runner.apps()[0].name, "Other");
        runner.terminate();
        let second = list_from(&json!({"env": {}, "apps": [{"name": "Third"}]}));
        runner.update_apps_and_env(second);
        assert_eq!(runner.env().get("SUNSHINE_CLIENT_WIDTH"), None);
    }
}
