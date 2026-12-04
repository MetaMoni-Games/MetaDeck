use std::collections::HashSet;
use std::path::Path;

use serde_json::Value;
use thiserror::Error;

use crate::apps::id::calculate_app_id;
use crate::env::{EnvError, Environment, parse_env_val};

const DEFAULT_EXIT_TIMEOUT_SECONDS: i64 = 5;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("No such node (apps)")]
    MissingApps,
    #[error("No such node (env)")]
    MissingEnv,
    #[error("No such node (name)")]
    MissingName,
    #[error("{0}")]
    Env(#[from] EnvError),
    #[error("global prep command list is not valid JSON: {0}")]
    InvalidGlobalPrepJson(String),
    #[error("No such node (prep_cmd)")]
    InvalidGlobalPrepList,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrepCommand {
    pub do_cmd: String,
    pub undo_cmd: String,
    pub elevated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub cmd: String,
    pub working_dir: String,
    pub output: String,
    pub image_path: String,
    pub prep_cmds: Vec<PrepCommand>,
    pub detached: Vec<String>,
    pub elevated: bool,
    pub auto_detach: bool,
    pub wait_all: bool,
    pub exit_timeout_seconds: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppList {
    pub env: Environment,
    pub apps: Vec<App>,
}

fn value_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) => Some(number.to_string()),
        Value::Null => Some("null".to_string()),
        Value::Array(_) | Value::Object(_) => Some(String::new()),
    }
}

fn value_as_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(flag) => Some(*flag),
        Value::Number(number) => match number.as_i64() {
            Some(1) => Some(true),
            Some(0) => Some(false),
            _ => None,
        },
        Value::String(text) => match text.trim() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        Value::Null => None,
        Value::Array(_) | Value::Object(_) => None,
    }
}

fn value_as_int(value: &Value) -> Option<i32> {
    match value {
        Value::Number(number) => number.as_i64().and_then(|n| i32::try_from(n).ok()),
        Value::Bool(flag) => Some(i32::from(*flag)),
        Value::String(text) => text.trim().parse::<i32>().ok(),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

fn optional_string(node: &Value, key: &str) -> Option<String> {
    node.get(key).and_then(value_as_string)
}

fn optional_bool(node: &Value, key: &str) -> Option<bool> {
    node.get(key).and_then(value_as_bool)
}

fn children(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(members) => members.values().collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => Vec::new(),
    }
}

pub fn parse_global_prep_cmds(value: &Value) -> Result<Vec<PrepCommand>, ParseError> {
    let parsed: Value;
    let list: &Value = match value {
        Value::String(text) => {
            if text.is_empty() {
                return Ok(Vec::new());
            }
            parsed = serde_json::from_str(text)
                .map_err(|err| ParseError::InvalidGlobalPrepJson(err.to_string()))?;
            &parsed
        }
        Value::Array(_) => value,
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => {
            return Err(ParseError::InvalidGlobalPrepList);
        }
    };

    let mut commands = Vec::new();
    for node in children(list) {
        commands.push(PrepCommand {
            do_cmd: optional_string(node, "do").unwrap_or_default(),
            undo_cmd: optional_string(node, "undo").unwrap_or_default(),
            elevated: optional_bool(node, "elevated").unwrap_or(false),
        });
    }
    Ok(commands)
}

impl AppList {
    pub fn parse(
        value: &Value,
        global_prep_cmds: &[PrepCommand],
        assets_dir: &Path,
    ) -> Result<Self, ParseError> {
        Self::parse_with_env(
            value,
            Environment::from_process(),
            global_prep_cmds,
            assets_dir,
        )
    }

    pub fn parse_with_env(
        value: &Value,
        base_env: Environment,
        global_prep_cmds: &[PrepCommand],
        assets_dir: &Path,
    ) -> Result<Self, ParseError> {
        let apps_node = value.get("apps").ok_or(ParseError::MissingApps)?;
        let env_node = value.get("env").ok_or(ParseError::MissingEnv)?;

        let mut this_env = base_env;
        if let Value::Object(members) = env_node {
            for (name, val) in members {
                let raw = value_as_string(val).unwrap_or_default();
                let expanded = parse_env_val(&this_env, &raw)?;
                this_env.set(name, expanded);
            }
        }

        let mut ids: HashSet<String> = HashSet::new();
        let mut apps: Vec<App> = Vec::new();
        for (position, app_node) in children(apps_node).into_iter().enumerate() {
            let index = i32::try_from(position).expect("app count fits in i32");
            let raw_name = optional_string(app_node, "name").ok_or(ParseError::MissingName)?;
            let name = parse_env_val(&this_env, &raw_name)?;
            let exclude_global_prep = optional_bool(app_node, "exclude-global-prep-cmd");

            let mut prep_cmds: Vec<PrepCommand> = Vec::new();
            if !exclude_global_prep.unwrap_or(false) {
                for prep_cmd in global_prep_cmds {
                    prep_cmds.push(PrepCommand {
                        do_cmd: parse_env_val(&this_env, &prep_cmd.do_cmd)?,
                        undo_cmd: parse_env_val(&this_env, &prep_cmd.undo_cmd)?,
                        elevated: prep_cmd.elevated,
                    });
                }
            }

            if let Some(prep_nodes) = app_node.get("prep-cmd") {
                for prep_node in children(prep_nodes) {
                    prep_cmds.push(PrepCommand {
                        do_cmd: parse_env_val(
                            &this_env,
                            &optional_string(prep_node, "do").unwrap_or_default(),
                        )?,
                        undo_cmd: parse_env_val(
                            &this_env,
                            &optional_string(prep_node, "undo").unwrap_or_default(),
                        )?,
                        elevated: optional_bool(prep_node, "elevated").unwrap_or(false),
                    });
                }
            }

            let mut detached: Vec<String> = Vec::new();
            if let Some(detached_nodes) = app_node.get("detached") {
                for detached_val in children(detached_nodes) {
                    let raw = value_as_string(detached_val).unwrap_or_default();
                    detached.push(parse_env_val(&this_env, &raw)?);
                }
            }

            let mut app = App::default();
            if let Some(output) = optional_string(app_node, "output") {
                app.output = parse_env_val(&this_env, &output)?;
            }
            if let Some(cmd) = optional_string(app_node, "cmd") {
                app.cmd = parse_env_val(&this_env, &cmd)?;
            }
            if let Some(working_dir) = optional_string(app_node, "working-dir") {
                app.working_dir = parse_env_val(&this_env, &working_dir)?.replace('"', "");
            }
            if let Some(image_path) = optional_string(app_node, "image-path") {
                app.image_path = parse_env_val(&this_env, &image_path)?;
            }

            app.elevated = optional_bool(app_node, "elevated").unwrap_or(false);
            app.auto_detach = optional_bool(app_node, "auto-detach").unwrap_or(true);
            app.wait_all = optional_bool(app_node, "wait-all").unwrap_or(true);
            app.exit_timeout_seconds = app_node
                .get("exit-timeout")
                .and_then(value_as_int)
                .map(i64::from)
                .unwrap_or(DEFAULT_EXIT_TIMEOUT_SECONDS);

            let (id_no_index, id_with_index) =
                calculate_app_id(&name, &app.image_path, index, assets_dir);
            app.id = if ids.contains(&id_no_index) {
                id_with_index
            } else {
                id_no_index
            };
            ids.insert(app.id.clone());

            app.name = name;
            app.prep_cmds = prep_cmds;
            app.detached = detached;
            apps.push(app);
        }

        Ok(Self {
            env: this_env,
            apps,
        })
    }

    pub fn find(&self, app_id: i32) -> Option<&App> {
        let wanted = app_id.to_string();
        self.apps.iter().find(|app| app.id == wanted)
    }

    pub fn get_app_image(&self, app_id: i32, assets_dir: &Path) -> std::path::PathBuf {
        let image_path = self
            .find(app_id)
            .map(|app| app.image_path.as_str())
            .unwrap_or("");
        crate::apps::image::validate_app_image_path(image_path, assets_dir)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::apps::id::calculate_crc32;

    fn base_env() -> Environment {
        let mut env = Environment::new();
        env.set("PATH", "C:\\bin");
        env
    }

    fn parse(value: &Value, global: &[PrepCommand]) -> Result<AppList, ParseError> {
        AppList::parse_with_env(value, base_env(), global, Path::new("assets"))
    }

    #[test]
    fn defaults_follow_sunshine() {
        let list = parse(&json!({"env": {}, "apps": [{"name": "Desktop"}]}), &[]).expect("parse");
        let app = &list.apps[0];
        assert_eq!(app.name, "Desktop");
        assert_eq!(app.cmd, "");
        assert_eq!(app.working_dir, "");
        assert_eq!(app.output, "");
        assert_eq!(app.image_path, "");
        assert!(!app.elevated);
        assert!(app.auto_detach);
        assert!(app.wait_all);
        assert_eq!(app.exit_timeout_seconds, 5);
        assert!(app.prep_cmds.is_empty());
        assert!(app.detached.is_empty());
    }

    #[test]
    fn id_is_crc_of_name_without_image() {
        let list = parse(&json!({"env": {}, "apps": [{"name": "Desktop"}]}), &[]).expect("parse");
        let expected = (calculate_crc32(b"Desktop") as i32)
            .wrapping_abs()
            .to_string();
        assert_eq!(list.apps[0].id, expected);
        assert_eq!(
            list.find(expected.parse().expect("int"))
                .expect("found")
                .name,
            "Desktop"
        );
    }

    #[test]
    fn duplicate_names_fall_back_to_indexed_ids() {
        let list = parse(
            &json!({"env": {}, "apps": [{"name": "Same"}, {"name": "Same"}, {"name": "Same"}]}),
            &[],
        )
        .expect("parse");
        let first = (calculate_crc32(b"Same") as i32).wrapping_abs().to_string();
        let second = (calculate_crc32(b"Same1") as i32)
            .wrapping_abs()
            .to_string();
        let third = (calculate_crc32(b"Same2") as i32)
            .wrapping_abs()
            .to_string();
        assert_eq!(list.apps[0].id, first);
        assert_eq!(list.apps[1].id, second);
        assert_eq!(list.apps[2].id, third);
    }

    #[test]
    fn full_app_node_is_parsed() {
        let value = json!({
            "env": {},
            "apps": [{
                "name": "Game",
                "cmd": "game.exe -x",
                "working-dir": "\"C:\\Games\\My Game\"",
                "output": "C:\\log.txt",
                "image-path": "game.png",
                "elevated": true,
                "auto-detach": false,
                "wait-all": false,
                "exit-timeout": 12,
                "prep-cmd": [{"do": "a", "undo": "b", "elevated": true}, {"do": "c"}],
                "detached": ["d1", "d2"]
            }]
        });
        let list = parse(&value, &[]).expect("parse");
        let app = &list.apps[0];
        assert_eq!(app.cmd, "game.exe -x");
        assert_eq!(app.working_dir, "C:\\Games\\My Game");
        assert_eq!(app.output, "C:\\log.txt");
        assert_eq!(app.image_path, "game.png");
        assert!(app.elevated);
        assert!(!app.auto_detach);
        assert!(!app.wait_all);
        assert_eq!(app.exit_timeout_seconds, 12);
        assert_eq!(
            app.prep_cmds,
            vec![
                PrepCommand {
                    do_cmd: "a".into(),
                    undo_cmd: "b".into(),
                    elevated: true
                },
                PrepCommand {
                    do_cmd: "c".into(),
                    undo_cmd: String::new(),
                    elevated: false
                },
            ]
        );
        assert_eq!(app.detached, vec!["d1", "d2"]);
    }

    #[test]
    fn env_values_chain_and_expand_everywhere() {
        let value = json!({
            "env": {"EXTRA": "$(PATH);D:\\tools", "TOOL": "$(extra)\\x"},
            "apps": [{
                "name": "n-$(TOOL)",
                "cmd": "$(TOOL) run",
                "prep-cmd": [{"do": "$(PATH)", "undo": "$$(PATH)"}],
                "detached": ["$(EXTRA)"]
            }]
        });
        let list = parse(&value, &[]).expect("parse");
        assert_eq!(list.env.get("EXTRA"), Some("C:\\bin;D:\\tools"));
        assert_eq!(list.env.get("TOOL"), Some("C:\\bin;D:\\tools\\x"));
        let app = &list.apps[0];
        assert_eq!(app.name, "n-C:\\bin;D:\\tools\\x");
        assert_eq!(app.cmd, "C:\\bin;D:\\tools\\x run");
        assert_eq!(app.prep_cmds[0].do_cmd, "C:\\bin");
        assert_eq!(app.prep_cmds[0].undo_cmd, "$(PATH)");
        assert_eq!(app.detached[0], "C:\\bin;D:\\tools");
    }

    #[test]
    fn env_order_is_preserved() {
        let value = json!({
            "env": {"B": "1", "A": "$(B)2"},
            "apps": []
        });
        let list = parse(&value, &[]).expect("parse");
        assert_eq!(list.env.get("A"), Some("12"));
    }

    #[test]
    fn global_prep_commands_come_first_and_can_be_excluded() {
        let global = vec![PrepCommand {
            do_cmd: "g-do $(PATH)".into(),
            undo_cmd: "g-undo".into(),
            elevated: true,
        }];
        let value = json!({
            "env": {},
            "apps": [
                {"name": "A", "prep-cmd": [{"do": "own"}]},
                {"name": "B", "exclude-global-prep-cmd": true, "prep-cmd": [{"do": "own"}]}
            ]
        });
        let list = parse(&value, &global).expect("parse");
        assert_eq!(list.apps[0].prep_cmds.len(), 2);
        assert_eq!(list.apps[0].prep_cmds[0].do_cmd, "g-do C:\\bin");
        assert!(list.apps[0].prep_cmds[0].elevated);
        assert_eq!(list.apps[0].prep_cmds[1].do_cmd, "own");
        assert_eq!(list.apps[1].prep_cmds.len(), 1);
    }

    #[test]
    fn missing_nodes_are_errors() {
        assert_eq!(
            parse(&json!({"env": {}}), &[]),
            Err(ParseError::MissingApps)
        );
        assert_eq!(
            parse(&json!({"apps": []}), &[]),
            Err(ParseError::MissingEnv)
        );
        assert_eq!(
            parse(&json!({"env": {}, "apps": [{"cmd": "x"}]}), &[]),
            Err(ParseError::MissingName)
        );
    }

    #[test]
    fn bad_env_expression_is_an_error() {
        let result = parse(&json!({"env": {}, "apps": [{"name": "$(PATH"}]}), &[]);
        assert_eq!(
            result,
            Err(ParseError::Env(EnvError::MissingClosingBracket))
        );
    }

    #[test]
    fn lenient_scalar_conversions_match_property_tree() {
        let value = json!({
            "env": {},
            "apps": [{"name": "A", "elevated": "true", "wait-all": 0, "exit-timeout": "9",
                      "auto-detach": "maybe", "cmd": 5}]
        });
        let list = parse(&value, &[]).expect("parse");
        let app = &list.apps[0];
        assert!(app.elevated);
        assert!(!app.wait_all);
        assert_eq!(app.exit_timeout_seconds, 9);
        assert!(app.auto_detach);
        assert_eq!(app.cmd, "5");
    }

    #[test]
    fn global_prep_cmds_parse_from_array_and_string() {
        let from_array = parse_global_prep_cmds(&json!([
            {"do": "a", "undo": "b", "elevated": true},
            {"undo": "only-undo"}
        ]))
        .expect("array");
        assert_eq!(from_array.len(), 2);
        assert!(from_array[0].elevated);
        assert_eq!(from_array[1].do_cmd, "");
        assert_eq!(from_array[1].undo_cmd, "only-undo");

        let from_string =
            parse_global_prep_cmds(&json!("[{\"do\":\"x\",\"undo\":\"y\"}]")).expect("string");
        assert_eq!(from_string[0].do_cmd, "x");
        assert!(
            parse_global_prep_cmds(&json!(""))
                .expect("empty")
                .is_empty()
        );
        assert!(parse_global_prep_cmds(&json!("{oops")).is_err());
        assert!(parse_global_prep_cmds(&json!(5)).is_err());
    }

    #[test]
    fn sunshine_default_apps_json_parses() {
        let text = std::fs::read_to_string(format!(
            "{}/vendor/sunshine/src_assets/windows/assets/apps.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .expect("apps.json");
        let value: Value = serde_json::from_str(&text).expect("json");
        let list = parse(&value, &[]).expect("parse");
        assert_eq!(list.apps.len(), 2);
        assert_eq!(list.apps[0].name, "Desktop");
        assert_eq!(list.apps[1].cmd, "steam://open/bigpicture");
        assert_eq!(
            list.apps[1].prep_cmds[0].undo_cmd,
            "steam://close/bigpicture"
        );
    }
}
