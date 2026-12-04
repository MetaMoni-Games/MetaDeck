use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tracing::{debug, error, info, warn};
use windows::Win32::Foundation::{ERROR_NO_ASSOCIATION, S_OK};
use windows::Win32::System::Threading::{CREATE_NEW_CONSOLE, CREATE_NO_WINDOW};
use windows::Win32::UI::Shell::{
    ASSOCF_NOTRUNCATE, ASSOCSTR_COMMAND, AssocQueryStringW, PathFindExtensionW, PathFindOnPathW,
    PathIsURLW, URL_PART_SCHEME, UrlGetPartW,
};
use windows::core::{HRESULT, PCWSTR, PWSTR};

use crate::env::Environment;
use crate::user_session::{self, UserToken};

static PER_USER_KEY_LOCK: Mutex<()> = Mutex::new(());

const MAX_PATH: usize = 260;
const SCHEME_BUFFER_LEN: usize = 128;
const TRAMPOLINE_COMMAND: &str = "cmd.exe /c start \"\" /wait \"%1\" %*";

fn is_c_space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r')
}

pub fn split_winmain(input: &str) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    let characters: Vec<char> = input.chars().collect();
    let mut index = 0;
    while index < characters.len() && is_c_space(characters[index]) {
        index += 1;
    }
    if index == characters.len() {
        return result;
    }

    let mut current = String::new();
    let mut inside_quoted = false;
    let mut backslash_count = 0usize;
    while index < characters.len() {
        let character = characters[index];
        if character == '"' {
            for _ in 0..backslash_count / 2 {
                current.push('\\');
            }
            if backslash_count.is_multiple_of(2) {
                inside_quoted = !inside_quoted;
            } else {
                current.push('"');
            }
            backslash_count = 0;
        } else if character == '\\' {
            backslash_count += 1;
        } else {
            for _ in 0..backslash_count {
                current.push('\\');
            }
            backslash_count = 0;
            if is_c_space(character) && !inside_quoted {
                result.push(std::mem::take(&mut current));
                while index < characters.len() && is_c_space(characters[index]) {
                    index += 1;
                }
                continue;
            }
            current.push(character);
        }
        index += 1;
    }
    for _ in 0..backslash_count {
        current.push('\\');
    }
    if !current.is_empty() || inside_quoted {
        result.push(current);
    }
    result
}

pub fn escape_argument(argument: &str) -> String {
    if !argument.contains([' ', '\t', '\n', '\u{0b}', '"']) {
        return argument.to_string();
    }

    let characters: Vec<char> = argument.chars().collect();
    let mut escaped = String::new();
    escaped.push('"');
    let mut index = 0;
    loop {
        let mut backslash_count = 0usize;
        while index < characters.len() && characters[index] == '\\' {
            index += 1;
            backslash_count += 1;
        }

        if index == characters.len() {
            for _ in 0..backslash_count * 2 {
                escaped.push('\\');
            }
            break;
        } else if characters[index] == '"' {
            for _ in 0..backslash_count * 2 + 1 {
                escaped.push('\\');
            }
        } else {
            for _ in 0..backslash_count {
                escaped.push('\\');
            }
        }

        escaped.push(characters[index]);
        index += 1;
    }
    escaped.push('"');
    escaped
}

pub fn escape_argument_for_cmd(argument: &str) -> String {
    let mut escaped = String::with_capacity(argument.len());
    for character in argument.chars() {
        if "()%!^\"<>&|".contains(character) {
            escaped.push('^');
        }
        escaped.push(character);
    }
    escaped
}

pub fn expand_shell_command(
    template: &str,
    raw_cmd_parts: &[String],
    working_dir: &str,
    needs_cmd_escaping: bool,
    find_on_path: &dyn Fn(&str, &str) -> Option<String>,
) -> String {
    let raw_target = raw_cmd_parts.first().map(String::as_str).unwrap_or("");
    let mut out = String::with_capacity(template.len());
    let mut characters = template.chars();
    while let Some(character) = characters.next() {
        if character != '%' {
            out.push(character);
            continue;
        }

        let Some(next) = characters.next() else {
            break;
        };

        match next.to_ascii_lowercase() {
            '%' => out.push('%'),
            digit @ '0'..='9' => {
                let mut index = digit as usize - '0' as usize;
                if digit != '0' {
                    index -= 1;
                }
                if let Some(part) = raw_cmd_parts.get(index) {
                    out.push_str(part);
                }
            }
            '*' => {
                for (index, part) in raw_cmd_parts.iter().enumerate().skip(1) {
                    if index > 1 {
                        out.push(' ');
                    }
                    let mut escaped = escape_argument(part);
                    if needs_cmd_escaping {
                        escaped = escape_argument_for_cmd(&escaped);
                    }
                    out.push_str(&escaped);
                }
            }
            'l' | 'd' | 'v' => {
                if raw_target.encode_utf16().count() >= MAX_PATH {
                    out.push_str(raw_target);
                } else if let Some(found) = find_on_path(raw_target, working_dir) {
                    out.push_str(&found);
                } else {
                    out.push_str(raw_target);
                }
            }
            'w' => out.push_str(working_dir),
            other => {
                warn!("Unsupported argument replacement: %{}", other as u32);
            }
        }
    }
    out
}

fn to_wide_null(text: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    wide
}

fn from_wide_null(buffer: &[u16]) -> String {
    let length = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

fn find_on_path_win32(target: &str, working_dir: &str) -> Option<String> {
    let mut path = [0u16; MAX_PATH];
    let wide_target: Vec<u16> = target.encode_utf16().collect();
    path[..wide_target.len()].copy_from_slice(&wide_target);
    let wide_dir = to_wide_null(working_dir);
    let other_dirs: [*const u16; 2] = [wide_dir.as_ptr(), std::ptr::null()];
    let found = unsafe { PathFindOnPathW(&mut path, Some(other_dirs.as_ptr())) };
    if found.as_bool() {
        Some(from_wide_null(&path))
    } else {
        None
    }
}

pub fn resolve_command_string(
    raw_cmd: &str,
    working_dir: &str,
    token: Option<&UserToken>,
    creation_flags: &mut u32,
) -> String {
    let raw_cmd_parts = split_winmain(raw_cmd);
    if raw_cmd_parts.is_empty() {
        warn!("Failed to split command string: {}", raw_cmd);
        return raw_cmd.to_string();
    }

    let raw_target = raw_cmd_parts[0].clone();
    let wide_target = to_wide_null(&raw_target);
    let lookup_string: String = if unsafe { PathIsURLW(PCWSTR(wide_target.as_ptr())) }.as_bool() {
        let mut scheme = [0u16; SCHEME_BUFFER_LEN];
        let mut out_len = scheme.len() as u32;
        let result: HRESULT = unsafe {
            UrlGetPartW(
                PCWSTR(wide_target.as_ptr()),
                PWSTR(scheme.as_mut_ptr()),
                &mut out_len,
                URL_PART_SCHEME.0 as u32,
                0,
            )
        }
        .into();
        if result != S_OK {
            warn!(
                "Failed to extract URL scheme from URL: {} [{:#x}]",
                raw_target, result.0
            );
            return raw_cmd.to_string();
        }
        from_wide_null(&scheme)
    } else {
        let extension_ptr = unsafe { PathFindExtensionW(PCWSTR(wide_target.as_ptr())) };
        if extension_ptr.is_null() || unsafe { *extension_ptr.0 } == 0 {
            return raw_cmd.to_string();
        }
        let extension = unsafe { extension_ptr.to_string() }.unwrap_or_default();
        if extension.eq_ignore_ascii_case(".exe") {
            return raw_cmd.to_string();
        }
        extension
    };

    let mut needs_cmd_escaping = false;
    let mut shell_command_string = [0u16; MAX_PATH];
    let wide_lookup = to_wide_null(&lookup_string);
    let wide_verb = to_wide_null("open");
    let mut result: HRESULT;
    let template: String;
    {
        let _guard = PER_USER_KEY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if token.is_some() && !user_session::override_per_user_predefined_keys(token) {
            return raw_cmd.to_string();
        }

        let mut out_len = shell_command_string.len() as u32;
        result = unsafe {
            AssocQueryStringW(
                ASSOCF_NOTRUNCATE,
                ASSOCSTR_COMMAND,
                PCWSTR(wide_lookup.as_ptr()),
                PCWSTR(wide_verb.as_ptr()),
                Some(PWSTR(shell_command_string.as_mut_ptr())),
                &mut out_len,
            )
        };

        if result == ERROR_NO_ASSOCIATION.to_hresult() {
            warn!("Using trampoline to handle target: {}", raw_cmd);
            template = TRAMPOLINE_COMMAND.to_string();
            needs_cmd_escaping = true;
            *creation_flags &= !CREATE_NEW_CONSOLE.0;
            *creation_flags |= CREATE_NO_WINDOW.0;
            result = S_OK;
        } else {
            template = from_wide_null(&shell_command_string);
        }

        if token.is_some() {
            user_session::override_per_user_predefined_keys(None);
        }
    }

    if result != S_OK {
        warn!(
            "Failed to query command string for raw command: {} [{:#x}]",
            raw_cmd, result.0
        );
        return raw_cmd.to_string();
    }

    let cmd_string = expand_shell_command(
        &template,
        &raw_cmd_parts,
        working_dir,
        needs_cmd_escaping,
        &find_on_path_win32,
    );
    info!(
        "Resolved user-provided command '{}' to '{}'",
        raw_cmd, cmd_string
    );
    cmd_string
}

fn search_path(name: &str, search_dirs: &[PathBuf], pathext: &str) -> Option<PathBuf> {
    for dir in search_dirs {
        let direct = dir.join(name);
        if Path::new(name).extension().is_some() && direct.is_file() {
            return Some(direct);
        }
        for extension in pathext.split(';') {
            if extension.is_empty() {
                continue;
            }
            let candidate = dir.join(format!("{name}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn find_working_directory(cmd: &str, env: &Environment) -> PathBuf {
    let parts = split_winmain(cmd);
    if parts.is_empty() {
        error!("Unable to parse command: {}", cmd);
        return PathBuf::new();
    }

    debug!("Parsed target [{}] from command [{}]", parts[0], cmd);

    if parts[0].contains("://") {
        return PathBuf::new();
    }

    let mut cmd_path = PathBuf::from(&parts[0]);
    if !cmd_path.is_absolute() {
        let pathext = std::env::var("PATHEXT").unwrap_or_default();
        let found = match env.get("PATH") {
            Some(path_value) => {
                let dirs: Vec<PathBuf> = path_value
                    .split(';')
                    .filter(|entry| !entry.is_empty())
                    .map(PathBuf::from)
                    .collect();
                search_path(&parts[0], &dirs, &pathext)
            }
            None => {
                let process_path = std::env::var("PATH").unwrap_or_default();
                let dirs: Vec<PathBuf> = process_path
                    .split(';')
                    .filter(|entry| !entry.is_empty())
                    .map(PathBuf::from)
                    .collect();
                search_path(&parts[0], &dirs, &pathext)
            }
        };
        match found {
            Some(path) => cmd_path = path,
            None => {
                error!(
                    "Unable to find executable [{}]. Is it in your PATH?",
                    parts[0]
                );
                return PathBuf::new();
            }
        }
    }

    debug!(
        "Resolved target [{}] to path [{}]",
        parts[0],
        cmd_path.display()
    );
    cmd_path.parent().map(Path::to_path_buf).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> Vec<String> {
        split_winmain(text)
    }

    #[test]
    fn splits_plain_words() {
        assert_eq!(parts("a b  c"), vec!["a", "b", "c"]);
        assert_eq!(parts("  lead trail  "), vec!["lead", "trail"]);
    }

    #[test]
    fn empty_input_has_no_parts() {
        assert!(parts("").is_empty());
        assert!(parts("   ").is_empty());
    }

    #[test]
    fn quotes_group_words() {
        assert_eq!(
            parts("\"C:\\Program Files\\app.exe\" --flag \"two words\""),
            vec!["C:\\Program Files\\app.exe", "--flag", "two words"]
        );
    }

    #[test]
    fn backslash_rules() {
        assert_eq!(parts("a\\\\b"), vec!["a\\\\b"]);
        assert_eq!(parts("\"a\\\"b\""), vec!["a\"b"]);
        assert_eq!(parts("\"a\\\\\" b"), vec!["a\\", "b"]);
        assert_eq!(parts("trail\\"), vec!["trail\\"]);
    }

    #[test]
    fn empty_quoted_token_is_kept() {
        assert_eq!(parts("a \"\" b"), vec!["a", "", "b"]);
    }

    #[test]
    fn url_is_one_token() {
        assert_eq!(
            parts("steam://open/bigpicture"),
            vec!["steam://open/bigpicture"]
        );
    }

    #[test]
    fn escape_argument_quotes_when_needed() {
        assert_eq!(escape_argument("plain"), "plain");
        assert_eq!(escape_argument("two words"), "\"two words\"");
        assert_eq!(escape_argument("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(escape_argument("dir \\"), "\"dir \\\\\"");
    }

    #[test]
    fn escape_argument_for_cmd_prefixes_metacharacters() {
        assert_eq!(escape_argument_for_cmd("a&b|c"), "a^&b^|c");
        assert_eq!(escape_argument_for_cmd("(x)%!^"), "^(x^)^%^!^^");
        assert_eq!(escape_argument_for_cmd("\"q\""), "^\"q^\"");
    }

    fn no_path(_: &str, _: &str) -> Option<String> {
        None
    }

    #[test]
    fn expansion_substitutes_arguments() {
        let raw = parts("target.txt one \"two words\"");
        let expanded =
            expand_shell_command("viewer \"%1\" %2 %*", &raw, "C:\\work", false, &no_path);
        assert_eq!(expanded, "viewer \"target.txt\" one one \"two words\"");
    }

    #[test]
    fn expansion_zero_is_first_argument() {
        let raw = parts("a b");
        assert_eq!(
            expand_shell_command("%0|%1|%2|%3", &raw, "", false, &no_path),
            "a|a|b|"
        );
    }

    #[test]
    fn expansion_percent_escape_and_dangling() {
        let raw = parts("a");
        assert_eq!(
            expand_shell_command("100%% done%", &raw, "", false, &no_path),
            "100% done"
        );
    }

    #[test]
    fn expansion_working_dir_and_path_lookup() {
        let raw = parts("tool.cfg");
        let finder = |target: &str, dir: &str| Some(format!("{dir}\\{target}"));
        assert_eq!(
            expand_shell_command("%W|%L|%d|%V", &raw, "C:\\work", false, &finder),
            "C:\\work|C:\\work\\tool.cfg|C:\\work\\tool.cfg|C:\\work\\tool.cfg"
        );
        assert_eq!(
            expand_shell_command("%L", &raw, "C:\\work", false, &no_path),
            "tool.cfg"
        );
    }

    #[test]
    fn expansion_unknown_code_is_dropped() {
        let raw = parts("a");
        assert_eq!(
            expand_shell_command("x%zy", &raw, "", false, &no_path),
            "xy"
        );
    }

    #[test]
    fn expansion_trampoline_escapes_for_cmd() {
        let raw = parts("steam://x a&b");
        let expanded = expand_shell_command(TRAMPOLINE_COMMAND, &raw, "", true, &no_path);
        assert_eq!(expanded, "cmd.exe /c start \"\" /wait \"steam://x\" a^&b");
    }

    #[test]
    fn exe_and_extensionless_commands_pass_through() {
        let mut flags = CREATE_NEW_CONSOLE.0;
        assert_eq!(
            resolve_command_string("cmd /c exit 0", "", None, &mut flags),
            "cmd /c exit 0"
        );
        assert_eq!(
            resolve_command_string("\"C:\\x y\\app.EXE\" -a", "", None, &mut flags),
            "\"C:\\x y\\app.EXE\" -a"
        );
        assert_eq!(flags, CREATE_NEW_CONSOLE.0);
    }

    #[test]
    fn empty_command_passes_through() {
        let mut flags = 0;
        assert_eq!(resolve_command_string("   ", "", None, &mut flags), "   ");
    }

    #[test]
    fn url_command_resolves_to_something_containing_the_url() {
        let mut flags = CREATE_NEW_CONSOLE.0;
        let resolved = resolve_command_string("steam://open/bigpicture", "C:\\", None, &mut flags);
        assert!(resolved.contains("steam://open/bigpicture"), "{resolved}");
    }

    #[test]
    fn document_extension_resolves_through_association() {
        let mut flags = CREATE_NEW_CONSOLE.0;
        let resolved =
            resolve_command_string("C:\\nonexistent\\note.txt", "C:\\", None, &mut flags);
        assert!(resolved.contains("note.txt"), "{resolved}");
    }

    #[test]
    fn working_directory_of_absolute_command() {
        let env = Environment::from_process();
        let dir = find_working_directory("\"C:\\Windows\\System32\\cmd.exe\" /c exit", &env);
        assert_eq!(dir, PathBuf::from("C:\\Windows\\System32"));
    }

    #[test]
    fn working_directory_of_path_command() {
        let env = Environment::from_process();
        let dir = find_working_directory("cmd /c exit 0", &env);
        assert!(
            dir.to_string_lossy().to_lowercase().ends_with("system32"),
            "{}",
            dir.display()
        );
    }

    #[test]
    fn working_directory_of_url_is_empty() {
        let env = Environment::from_process();
        assert_eq!(
            find_working_directory("steam://open/bigpicture", &env),
            PathBuf::new()
        );
        assert_eq!(find_working_directory("", &env), PathBuf::new());
    }

    #[test]
    fn working_directory_of_unknown_command_is_empty() {
        let env = Environment::from_process();
        assert_eq!(
            find_working_directory("definitely-not-a-real-binary-xyz", &env),
            PathBuf::new()
        );
    }
}
