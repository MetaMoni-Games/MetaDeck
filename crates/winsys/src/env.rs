use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum EnvError {
    #[error("Missing closing bracket ')'")]
    MissingClosingBracket,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environment {
    entries: Vec<(String, String)>,
}

impl Environment {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_process() -> Self {
        let mut environment = Self::new();
        for (name, value) in std::env::vars_os() {
            environment.entries.push((
                name.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            ));
        }
        environment
    }

    pub fn find_name(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
            .map(|(existing, _)| existing.as_str())
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn get_or_empty(&self, name: &str) -> &str {
        self.get(name).unwrap_or("")
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        let value: String = value.into();
        for (existing, current) in &mut self.entries {
            if existing.eq_ignore_ascii_case(name) {
                *current = value;
                return;
            }
        }
        self.entries.push((name.to_string(), value));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn find_match(bytes: &[u8], open: usize) -> Result<usize, EnvError> {
    let mut stack: i32 = 0;
    let mut index = open;
    loop {
        match bytes.get(index) {
            Some(b'(') => stack += 1,
            Some(b')') => stack -= 1,
            Some(_) => {}
            None => return Err(EnvError::MissingClosingBracket),
        }
        if stack == 0 {
            return Ok(index);
        }
        index += 1;
    }
}

fn find_dollar(bytes: &[u8], from: usize) -> usize {
    let mut index = from;
    while index < bytes.len() {
        if bytes[index] == b'$' {
            return index;
        }
        index += 1;
    }
    bytes.len()
}

pub fn parse_env_val(env: &Environment, val_raw: &str) -> Result<String, EnvError> {
    let bytes = val_raw.as_bytes();
    let end = bytes.len();
    let mut out = String::with_capacity(val_raw.len());
    let mut pos = 0;
    let mut dollar = find_dollar(bytes, pos);

    while dollar != end {
        let mut next = dollar + 1;
        if next != end {
            match bytes[next] {
                b'(' => {
                    out.push_str(&val_raw[pos..dollar]);
                    let var_begin = next + 1;
                    let var_end = find_match(bytes, next)?;
                    let var_name = &val_raw[var_begin..var_end];
                    out.push_str(env.get_or_empty(var_name));
                    pos = var_end + 1;
                    next = var_end;
                }
                b'$' => {
                    out.push_str(&val_raw[pos..next]);
                    pos = next + 1;
                    next += 1;
                }
                _ => {}
            }
            dollar = find_dollar(bytes, next);
        } else {
            dollar = next;
        }
    }

    out.push_str(&val_raw[pos..dollar]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Environment {
        let mut env = Environment::new();
        env.set("PATH", "C:\\bin");
        env.set("ProgramFiles(x86)", "C:\\Program Files (x86)");
        env
    }

    #[test]
    fn plain_text_is_unchanged() {
        assert_eq!(
            parse_env_val(&sample(), "hello world").unwrap(),
            "hello world"
        );
        assert_eq!(parse_env_val(&sample(), "").unwrap(), "");
    }

    #[test]
    fn substitutes_case_insensitively() {
        assert_eq!(parse_env_val(&sample(), "$(path);x").unwrap(), "C:\\bin;x");
        assert_eq!(parse_env_val(&sample(), "a$(PATH)b").unwrap(), "aC:\\binb");
    }

    #[test]
    fn nested_parentheses_in_name() {
        assert_eq!(
            parse_env_val(&sample(), "$(ProgramFiles(x86))\\Steam").unwrap(),
            "C:\\Program Files (x86)\\Steam"
        );
    }

    #[test]
    fn unknown_variable_expands_to_empty() {
        assert_eq!(parse_env_val(&sample(), "[$(NOPE)]").unwrap(), "[]");
    }

    #[test]
    fn double_dollar_escapes() {
        assert_eq!(parse_env_val(&sample(), "cost $$5").unwrap(), "cost $5");
        assert_eq!(parse_env_val(&sample(), "$$(PATH)").unwrap(), "$(PATH)");
    }

    #[test]
    fn lone_dollar_is_kept() {
        assert_eq!(parse_env_val(&sample(), "a$b").unwrap(), "a$b");
        assert_eq!(parse_env_val(&sample(), "a$").unwrap(), "a$");
    }

    #[test]
    fn missing_bracket_is_an_error() {
        assert_eq!(
            parse_env_val(&sample(), "$(PATH"),
            Err(EnvError::MissingClosingBracket)
        );
        assert_eq!(
            parse_env_val(&sample(), "$(a(b)"),
            Err(EnvError::MissingClosingBracket)
        );
    }

    #[test]
    fn multiple_substitutions() {
        assert_eq!(
            parse_env_val(&sample(), "$(PATH)$(PATH)").unwrap(),
            "C:\\binC:\\bin"
        );
    }

    #[test]
    fn set_replaces_case_insensitively_and_keeps_name() {
        let mut env = sample();
        env.set("path", "D:\\x");
        assert_eq!(env.get("PATH"), Some("D:\\x"));
        assert_eq!(env.find_name("path"), Some("PATH"));
        assert_eq!(env.len(), 2);
    }
}
