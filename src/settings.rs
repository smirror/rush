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

#[derive(Default)]
pub struct Settings {
    pub aliases: Aliases,
    pub env: Environment,
    pub suggest: bool,
    pub git_prompt: bool,
    pub highlight: bool,
    pub prompts: Option<(String, String)>,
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
            | "highlight"
    )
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

    pub fn apply(&mut self, cmd: &Command) -> Result<(), String> {
        let args = cmd.args.as_slice();
        match cmd.program.as_str() {
            "highlight" => {
                self.highlight = match args {
                    [value] if value == "on" => true,
                    [value] if value == "off" => false,
                    _ => return Err("usage: highlight on|off".into()),
                }
            }
            "gitprompt" => {
                self.git_prompt = match args {
                    [value] if value == "on" => true,
                    [value] if value == "off" => false,
                    _ => return Err("usage: gitprompt on|off".into()),
                }
            }
            "suggest" => {
                self.suggest = match args {
                    [value] if value == "on" => true,
                    [value] if value == "off" => false,
                    _ => return Err("usage: suggest on|off".into()),
                }
            }
            "prompt" => {
                self.prompts = match args {
                    [reset] if reset == "reset" => None,
                    [ok, fail]
                        if args.iter().all(|s| {
                            !s.trim().is_empty()
                                && s.len() <= 120
                                && !s.chars().any(char::is_control)
                        }) =>
                    {
                        Some((ok.clone(), fail.clone()))
                    }
                    _ => return Err("usage: prompt 'OK> ' 'ERR> ' | prompt reset".into()),
                }
            }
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
                self.aliases.insert(name.to_owned(), argv);
            }
            "unalias" => {
                let [name] = args else {
                    return Err("usage: unalias NAME".into());
                };
                self.aliases
                    .remove(name)
                    .ok_or_else(|| format!("unalias: 未定義: {name:?}"))?;
            }
            "export" => {
                let (name, value) = match args {
                    [spec] => spec.split_once('=').ok_or("usage: export NAME=VALUE")?,
                    [name, value] => (name.as_str(), value.as_str()),
                    _ => return Err("usage: export NAME=VALUE".into()),
                };
                self.env.set(identifier(name)?, Some(value.to_owned()))?;
            }
            "unset" => {
                let [name] = args else {
                    return Err("usage: unset NAME".into());
                };
                self.env.set(identifier(name)?, None)?;
            }
            "path" => {
                let [where_, dir] = args else {
                    return Err("usage: path prepend|append DIR".into());
                };
                if dir.is_empty() || dir.contains(':') {
                    return Err("path: 空または : を含むパスです".into());
                }
                let path = self.env.get("PATH").unwrap_or_default();
                let new = match where_.as_str() {
                    "prepend" | "append" if path.is_empty() => dir.clone(),
                    "prepend" => format!("{dir}:{path}"),
                    "append" => format!("{path}:{dir}"),
                    _ => return Err("usage: path prepend|append DIR".into()),
                };
                self.env.set("PATH", Some(new))?;
            }
            _ => return Err(format!("設定項目ではありません: {:?}", cmd.program)),
        }
        Ok(())
    }
}

// 一段だけ展開。引数に含まれる空白や演算子は構文として再解釈しない。
pub fn expand(aliases: &Aliases, cmd: &mut Command) {
    if let Some(words) = aliases.get(&cmd.program) {
        cmd.literal_alias = false;
        cmd.clipboard_request = false;
        cmd.session_request = false;
        cmd.program.clone_from(&words[0]);
        if let Some(pos) = &mut cmd.first_list {
            *pos += words.len() - 1;
        }
        cmd.args.splice(0..0, words[1..].iter().cloned());
    }
}
