//! 対話の設定はデータとして読む。起動時にスクリプトを評価しない。
use crate::{
    language::identifier,
    parser::{self, Command},
    runtime::Environment,
};
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub type Aliases = BTreeMap<String, Vec<String>>;

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub enum Prompt {
    #[default]
    Default,
    Fixed(String, String),
    Starship,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub aliases: Aliases,
    pub env: Environment,
    pub suggest: bool,
    pub git_prompt: bool,
    pub highlight: bool,
    pub prompt: Prompt,
    pub kube: crate::kube::Preferences,
}

fn simple(text: &str) -> Result<Command, String> {
    let plans = parser::parse(text).map_err(|e| e.to_string())?;
    let Ok([plan]) = <[_; 1]>::try_from(plans) else {
        return Err("設定は 1 行につき 1 件です".into());
    };
    let plan = plan.resolve(false, Ok)?;
    let Ok([cmd]) = <[_; 1]>::try_from(plan.commands) else {
        return Err("設定にパイプは使えません".into());
    };
    if cmd.first_list.is_some() {
        return Err("設定に配列展開は使えません".into());
    }
    if plan.background || cmd.bytes.is_some() || !cmd.redirects.is_empty() {
        return Err("設定に & やリダイレクトは使えません".into());
    }
    Ok(cmd)
}

pub fn validate_alias(cmd: &Command) -> Result<(), String> {
    if cmd.program == "alias" {
        if cmd.first_list.is_some() {
            return Err("別名の定義にリスト展開は使えません".into());
        }
        // The definition is stored as plain words, so check every position
        // that can become a command name later: `alias NAME COMMAND`,
        // `alias NAME pin PIN COMMAND` and `alias NAME alias NAME2 COMMAND`.
        let mut command = 1;
        while let Some(word) = cmd.args.get(command) {
            if cmd.values.contains(&command) {
                return Err(crate::word::VALUE_AS_COMMAND.into());
            }
            if !matches!(word.as_str(), "pin" | "alias") {
                break;
            }
            command += 2;
        }
        if cmd.args.len() == 1 && !cmd.literal_alias {
            return Err("alias NAME=... は直接記述してください。値を渡す場合は alias NAME COMMAND ARG ... を使います".into());
        }
    }
    Ok(())
}

pub fn directive(name: &str) -> bool {
    matches!(
        name,
        "alias"
            | "unalias"
            | "export"
            | "unset"
            | "path"
            | "prompt"
            | "suggest"
            | "gitprompt"
            | "kubeprod"
            | "kubealias"
            | "kubeshow"
            | "highlight"
    )
}

// Preparing a change must not read PATH, apply a setting or touch the
// filesystem. Both the editor and the interpreter validate the same argv.
pub(crate) enum Change {
    Highlight(bool),
    GitPrompt(bool),
    Suggest(bool),
    Prompt(Prompt),
    Kube(crate::kube::Directive),
    Alias(String, Vec<String>),
    Unalias(String),
    Env(String, Option<String>),
    Path { prepend: bool, dir: String },
}

impl Settings {
    pub fn load(&mut self, path: &Path) {
        match Self::read(path) {
            Ok(text) => {
                let _ = self.parse(&text, false);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => eprintln!("rush: .rushrc: {e}"),
        }
    }

    pub fn reload(&mut self, path: &Path) -> Result<(), String> {
        let text = Self::read(path).map_err(|e| format!("reload: {path:?}: {e}"))?;
        let mut next = Settings::default();
        next.parse(&text, true)?;
        *self = next;
        Ok(())
    }

    fn read(path: &Path) -> io::Result<String> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOFOLLOW)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("通常ファイルが必要です"));
        }
        let mut text = String::new();
        file.take(65537).read_to_string(&mut text)?;
        if text.len() > 65536 {
            return Err(io::Error::other("設定は 64 KiB までです"));
        }
        Ok(text)
    }

    fn parse(&mut self, source: &str, strict: bool) -> Result<(), String> {
        for (i, line) in source.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Err(e) = simple(line).and_then(|cmd| self.apply(&cmd)) {
                let message = format!(".rushrc:{}: {e}", i + 1);
                if strict {
                    return Err(message);
                }
                eprintln!("rush: {message}");
            }
        }
        Ok(())
    }

    pub(crate) fn prepare(cmd: &Command, aliases: &Aliases) -> Result<Change, String> {
        let args = cmd.args.as_slice();
        Ok(match cmd.program.as_str() {
            key @ ("highlight" | "gitprompt" | "suggest") => {
                let enabled = match args {
                    [value] if value == "on" => true,
                    [value] if value == "off" => false,
                    _ => return Err(format!("usage: {key} on|off")),
                };
                match key {
                    "highlight" => Change::Highlight(enabled),
                    "gitprompt" => Change::GitPrompt(enabled),
                    _ => Change::Suggest(enabled),
                }
            }
            key @ ("kubeprod" | "kubealias" | "kubeshow") => {
                Change::Kube(crate::kube::Directive::parse(key, args)?)
            }
            "prompt" => Change::Prompt(match args {
                [style] if style == "reset" => Prompt::Default,
                [style] if style == "starship" => Prompt::Starship,
                [ok, fail]
                    if args.iter().all(|s| {
                        !s.trim().is_empty() && s.len() <= 120 && !s.chars().any(char::is_control)
                    }) =>
                {
                    Prompt::Fixed(ok.clone(), fail.clone())
                }
                _ => {
                    return Err(
                        "usage: prompt 'OK> ' 'ERR> ' | prompt starship | prompt reset".into(),
                    );
                }
            }),
            "alias" => {
                validate_alias(cmd)?;
                let (name, argv) = match args {
                    [spec] => {
                        let (name, value) = spec
                            .split_once('=')
                            .ok_or("usage: alias NAME='COMMAND ...'")?;
                        let c = simple(value)?;
                        (name, std::iter::once(c.program).chain(c.args).collect())
                    }
                    [name, tail @ ..] if !tail.is_empty() => (name.as_str(), tail.to_vec()),
                    _ => return Err("usage: alias NAME='COMMAND ...'".into()),
                };
                identifier(name)?;
                if directive(name)
                    || argv[0].is_empty()
                    || argv.len() > 96
                    || argv.iter().map(String::len).sum::<usize>() > 4096
                {
                    return Err("alias: 無効な名前または定義です".into());
                }
                Change::Alias(name.to_owned(), argv)
            }
            "unalias" => {
                let [name] = args else {
                    return Err("usage: unalias NAME".into());
                };
                if !aliases.contains_key(name) {
                    return Err(format!("unalias: 未定義: {name:?}"));
                }
                Change::Unalias(name.clone())
            }
            "export" => {
                let (name, value) = match args {
                    [spec] => spec.split_once('=').ok_or("usage: export NAME=VALUE")?,
                    [name, value] => (name.as_str(), value.as_str()),
                    _ => return Err("usage: export NAME=VALUE".into()),
                };
                Change::Env(identifier(name)?.into(), Some(value.to_owned()))
            }
            "unset" => {
                let [name] = args else {
                    return Err("usage: unset NAME".into());
                };
                Change::Env(identifier(name)?.into(), None)
            }
            "path" => {
                let [where_, dir] = args else {
                    return Err("usage: path prepend|append DIR".into());
                };
                if dir.is_empty() || dir.contains(':') {
                    return Err("path: 空または : を含むパスです".into());
                }
                let prepend = match where_.as_str() {
                    "prepend" => true,
                    "append" => false,
                    _ => return Err("usage: path prepend|append DIR".into()),
                };
                Change::Path {
                    prepend,
                    dir: dir.clone(),
                }
            }
            _ => return Err(format!("設定項目ではありません: {:?}", cmd.program)),
        })
    }

    pub fn apply(&mut self, cmd: &Command) -> Result<(), String> {
        match Self::prepare(cmd, &self.aliases)? {
            Change::Highlight(enabled) => self.highlight = enabled,
            Change::GitPrompt(enabled) => self.git_prompt = enabled,
            Change::Suggest(enabled) => self.suggest = enabled,
            Change::Prompt(prompt) => self.prompt = prompt,
            Change::Kube(change) => self.kube.apply(change)?,
            Change::Alias(name, argv) => {
                self.aliases.insert(name, argv);
            }
            Change::Unalias(name) => {
                self.aliases.remove(&name);
            }
            Change::Env(key, value) => self.env.set(&key, value)?,
            Change::Path { prepend, dir } => {
                let path = self.env.get("PATH").unwrap_or_default();
                let new = if path.is_empty() {
                    dir
                } else if prepend {
                    format!("{dir}:{path}")
                } else {
                    format!("{path}:{dir}")
                };
                self.env.set("PATH", Some(new))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_style_is_independent_and_reload_is_atomic() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(".rushrc");
        let mut settings = Settings::default();
        assert!(matches!(settings.prompt, Prompt::Default));
        std::fs::write(&path, "prompt starship\nprompt invalid\n").unwrap();
        settings.load(&path);
        assert!(matches!(settings.prompt, Prompt::Starship));
        assert!(!settings.git_prompt);
        settings
            .parse("gitprompt on\nprompt 'OK> ' 'ERR> '", true)
            .unwrap();
        assert!(
            matches!(&settings.prompt, Prompt::Fixed(ok, err) if ok == "OK> " && err == "ERR> ")
        );
        assert!(settings.reload(&path).is_err());
        assert!(settings.git_prompt && matches!(settings.prompt, Prompt::Fixed(..)));
        std::fs::write(&path, "prompt starship\ngitprompt on\n").unwrap();
        settings.reload(&path).unwrap();
        assert!(settings.git_prompt && matches!(settings.prompt, Prompt::Starship));
        settings.parse("prompt reset", true).unwrap();
        assert!(settings.git_prompt && matches!(settings.prompt, Prompt::Default));
    }
}
