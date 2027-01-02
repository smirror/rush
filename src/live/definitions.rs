//! 既知のコマンドの典型的な入出力。実行可否の判断には使わない。
use super::Stage;
use std::fmt::Write;

pub(super) const COMMANDS: &[&str] = &[
    "alias",
    "awk",
    "bg",
    "cat",
    "cd",
    "chmod",
    "compare",
    "cp",
    "curl",
    "cut",
    "date",
    "diff",
    "du",
    "echo",
    "env",
    "exit",
    "export",
    "fg",
    "find",
    "git",
    "grep",
    "gunzip",
    "gzip",
    "head",
    "image",
    "jobs",
    "jq",
    "kill",
    "less",
    "ls",
    "mkdir",
    "mv",
    "path",
    "pin",
    "pin-from",
    "pins",
    "printenv",
    "printf",
    "prompt",
    "ps",
    "pwd",
    "read",
    "recall",
    "rg",
    "rm",
    "rmdir",
    "sed",
    "sleep",
    "sort",
    "suggest",
    "tail",
    "tar",
    "tee",
    "touch",
    "tr",
    "unalias",
    "uniq",
    "unpin",
    "unset",
    "wait",
    "wc",
    "which",
    "dirs",
    "jump",
    "gitprompt",
    "kubeprod",
    "kubealias",
    "kubeshow",
    "highlight",
    "reload",
    "timeline",
    "flow",
    "table",
    "session",
    "view",
];

#[derive(Copy, Clone)]
pub(super) enum Stream {
    Text,
    Json,
    Gzip,
    Unknown,
}

// Rules for commands whose long flags are equivalent to a single short
// flag. Never use an option from another command merely because it has
// the same spelling (e.g. grep -r vs rg -r).
struct Options {
    short: &'static str,
    long: &'static [(&'static str, char)],
    exclusive: &'static [&'static str],
}

fn rules(name: &str) -> Option<Options> {
    let search = &[("--ignore-case", 'i'), ("--line-number", 'n')];
    Some(match name {
        "grep" => Options {
            short: "ivncEwFxrR",
            long: search,
            exclusive: &["EF"],
        },
        "rg" => Options {
            short: "ivncwFx",
            long: search,
            exclusive: &[],
        },
        "uniq" => Options {
            short: "cdiu",
            long: &[("--count", 'c'), ("--repeated", 'd'), ("--unique", 'u')],
            exclusive: &["du"],
        },
        "sort" => Options {
            short: "rfnou",
            long: &[
                ("--reverse", 'r'),
                ("--numeric-sort", 'n'),
                ("--output", 'o'),
            ],
            exclusive: &[],
        },
        "wc" => Options {
            short: "l",
            long: &[("--lines", 'l')],
            exclusive: &[],
        },
        "mv" => Options {
            short: "ifv",
            long: &[],
            exclusive: &["if"],
        },
        "cp" => Options {
            short: "ariRfpv",
            long: &[("--recursive", 'R')],
            exclusive: &["if"],
        },
        _ => return None,
    })
}

impl Stage {
    pub(super) fn flag(&self, c: char) -> bool {
        let rule = rules(self.executable());
        self.operands().0.iter().any(|f| {
            if f.starts_with("--") {
                rule.as_ref()
                    .is_some_and(|r| r.long.contains(&(f.as_str(), c)))
            } else {
                f.contains(c)
            }
        })
    }
    // rm の -i/-f は集合ではなく、別名の先頭引数を含め左から順に上書きする。
    pub(super) fn removal(&self) -> Option<&'static str> {
        const ASK: &str = "削除（確認指定）";
        const FORCE: &str = "削除（確認なし指定）";
        if self.dynamic.is_some() {
            return None;
        }
        let (flags, targets) = self.operands();
        let mut action = "削除";
        for flag in flags {
            match flag.as_str() {
                "--" => return Some(action),
                "--force" | "--interactive=never" => action = FORCE,
                "--interactive" | "--interactive=always" => action = ASK,
                "--recursive" | "--verbose" | "--dir" => (),
                _ if flag.starts_with("--") => return None,
                _ => {
                    for opt in flag[1..].chars() {
                        match opt {
                            'i' => action = ASK,
                            'f' => action = FORCE,
                            'r' | 'R' | 'v' | 'd' => (),
                            _ => return None,
                        }
                    }
                }
            }
        }
        // 展開結果やオペランド後のオプションは OS によって解釈が変わる。
        if targets.iter().any(|s| s.starts_with('-') && s != "-") {
            return None;
        }
        Some(action)
    }

    pub(super) fn redirect_warning(&self) -> Option<&'static str> {
        self.overwrite.then_some("[警告: 上書き] ")
    }

    // rm has no short options taking values in our supported subset. Do not
    // search arbitrary strings for an option letter. A separate, unambiguous
    // -r remains worth warning about even with other unknown arguments.
    fn removal_flag(&self, c: char) -> bool {
        self.operands().0.iter().any(|s| {
            s.strip_prefix('-')
                .is_some_and(|s| s.chars().all(|ch| "ifrvRd".contains(ch)) && s.contains(c))
        })
    }

    pub(super) fn recursive(&self) -> bool {
        match self.executable() {
            "rm" => {
                self.removal_flag('r')
                    || self.removal_flag('R')
                    || self.operands().0.iter().any(|s| s == "--recursive")
            }
            "chmod" if self.understood_options() => {
                self.flag('R') || self.operands().0.iter().any(|s| s == "--recursive")
            }
            _ => false,
        }
    }

    // -e and -f consume the rest of a cluster or the next word, even if it
    // looks like another option. Never inspect the script, file or suffix.
    fn sed_in_place(&self) -> Option<bool> {
        let mut words = self.words[1..].iter();
        let mut in_place = false;
        while let Some(word) = words.next() {
            match word.as_str() {
                "--" => break,
                "--in-place" => in_place = true,
                "--expression" | "--file" => {
                    words.next()?;
                }
                "--quiet" | "--silent" | "--regexp-extended" => (),
                s if s.starts_with("--in-place=") => in_place = true,
                s if s.starts_with("--expression=") || s.starts_with("--file=") => (),
                s if s.starts_with("--") => return None,
                s if s.starts_with('-') && s != "-" => {
                    let mut flags = s[1..].chars();
                    while let Some(flag) = flags.next() {
                        match flag {
                            'n' | 'E' | 'r' => (),
                            'i' => {
                                in_place = true;
                                break;
                            }
                            'e' | 'f' => {
                                if flags.as_str().is_empty() {
                                    words.next()?;
                                }
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                _ => {
                    if words.any(|s| s.starts_with('-') && s != "-") {
                        return None;
                    }
                    break;
                }
            }
        }
        Some(in_place)
    }

    pub(super) fn command_warning(&self) -> Option<&'static str> {
        let (flags, args) = self.operands();
        let long = |flag: &str| flags.iter().any(|s| s == flag);
        match self.executable() {
            "rm" if self.removal().is_none() => {
                if self.recursive() {
                    Some("[注意: 再帰指定あり] ")
                } else if self.removal_flag('f') || long("--force") || long("--interactive=never") {
                    Some("[注意: 強制指定あり] ")
                } else if args.iter().any(|s| s.contains(['*', '?']) || s == "/") {
                    Some("[注意: 対象範囲を確認] ")
                } else {
                    None
                }
            }
            "rm" if self.recursive() => Some("[警告: 再帰削除] "),
            "rm" if self.removal_flag('f')
                || long("--force")
                || long("--interactive=never")
                || args.iter().any(|s| s.contains(['*', '?']) || s == "/") =>
            {
                Some("[警告: 削除対象を確認] ")
            }
            "chmod" if self.dynamic.is_none() && self.recursive() => Some("[警告: 再帰権限変更] "),
            "find"
                if self.dynamic.is_none()
                    && matches!(&self.words[1..], [paths @ .., action] if action == "-delete"
                        && paths.iter().all(|s| !s.starts_with('-') && !matches!(s.as_str(), "!" | "(" | ")"))) =>
            {
                Some("[警告: 検索結果を削除] ")
            }
            // In a longer expression -delete may itself be an operand.
            // Keep the risk visible without asserting an action.
            "find" if self.words[1..].iter().any(|s| s == "-delete") => {
                Some("[注意: -delete の位置と意味を確認] ")
            }
            "sed" if self.dynamic.is_none() && self.sed_in_place() == Some(true) => {
                Some("[警告: 直接編集] ")
            }
            "git"
                if self.git_command().is_some_and(|args| {
                    args.first().is_some_and(|s| s == "reset")
                        && args
                            .iter()
                            .take_while(|s| *s != "--")
                            .any(|s| s == "--hard")
                }) =>
            {
                Some("[警告: 変更を破棄] ")
            }
            _ => None,
        }
    }

    // Global Git options may consume a word which itself looks like a verb.
    // Only recognize forms whose arity we know; never read the target repo.
    fn git_command(&self) -> Option<&[String]> {
        if self.dynamic.is_some() {
            return None;
        }
        let mut args = &self.words[1..];
        let mut pager = None;
        while let Some((option, rest)) = args.split_first() {
            args = match option.as_str() {
                "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" => rest.get(1..)?,
                "--no-pager" | "--paginate" | "-p" | "-P" => {
                    let enabled = matches!(option.as_str(), "-p" | "--paginate");
                    if pager
                        .replace(enabled)
                        .is_some_and(|previous| previous != enabled)
                    {
                        return None;
                    }
                    rest
                }
                "--bare" | "--no-optional-locks" => rest,
                s if ["-C", "-c", "--git-dir=", "--work-tree=", "--namespace="]
                    .iter()
                    .any(|p| s.starts_with(p) && s.len() > p.len()) =>
                {
                    rest
                }
                s if s.starts_with('-') => return None,
                _ => break,
            };
        }
        // Global options only locate the verb. Do not infer reset's mode
        // until its own options, revision count and -- boundary agree.
        if let [verb, tail @ ..] = args
            && verb == "reset"
            && !Self::reset_options(tail)
        {
            return None;
        }
        Some(args)
    }

    fn reset_options(args: &[String]) -> bool {
        let mut mode = None;
        let mut revision = false;
        for (i, arg) in args.iter().enumerate() {
            match arg.as_str() {
                "--" => return mode.is_none() || i + 1 == args.len(),
                "--hard" | "--soft" | "--mixed" | "--merge" | "--keep" => {
                    if mode.replace(arg).is_some() {
                        return false;
                    }
                }
                "--quiet" | "-q" => (),
                s if s.starts_with('-') || s.is_empty() || revision => return false,
                _ => revision = true,
            }
        }
        true
    }

    // Some tools accept options after the first operand, others do not.
    // Do not infer a default effect or stream type from just the prefix.
    fn late_option(&self) -> bool {
        let (flags, args) = self.operands();
        !flags.iter().any(|s| s == "--") && args.iter().any(|s| s.starts_with('-') && s != "-")
    }
    fn opts(&self, shorts: &str, longs: &[&str]) -> bool {
        !self.late_option()
            && self.operands().0.iter().all(|s| {
                s == "--"
                    || longs.contains(&s.as_str())
                    || (!s.starts_with("--") && s[1..].chars().all(|c| shorts.contains(c)))
            })
    }
    fn gzip_opts(&self) -> bool {
        self.opts(
            "123456789cdfknqv",
            &[
                "--stdout",
                "--to-stdout",
                "--decompress",
                "--uncompress",
                "--keep",
                "--force",
            ],
        )
    }
    fn decompress(&self) -> bool {
        self.flag('d')
            || self
                .operands()
                .0
                .iter()
                .any(|s| matches!(s.as_str(), "--decompress" | "--uncompress"))
    }
    fn stdout(&self) -> bool {
        self.flag('c')
            || self
                .operands()
                .0
                .iter()
                .any(|s| matches!(s.as_str(), "--stdout" | "--to-stdout"))
    }
    // A fallback description is only valid for options we understand.
    // Use the same gate for action, output and downstream diagnostics.
    pub(super) fn understood_options(&self) -> bool {
        if let Some(r) = rules(self.executable()) {
            return !self.late_option()
                && self.operands().0.iter().all(|s| {
                    s == "--"
                        || r.long.iter().any(|(long, _)| s == long)
                        || (!s.starts_with("--") && s[1..].chars().all(|c| r.short.contains(c)))
                })
                && r.exclusive
                    .iter()
                    .all(|group| group.chars().filter(|c| self.flag(*c)).count() <= 1);
        }
        match self.executable() {
            "gzip" | "gunzip" => self.gzip_opts() || self.gzip_inspect().is_some(),
            "jq" => self.jq_opts(),
            "ls" => self.opts("alARh1dtSFr", &["--all"]),
            "cat" => self.opts("nbsvET", &["--number"]),
            "chmod" => self.opts("Rfv", &["--recursive"]),
            "mkdir" => self.opts("p", &["--parents"]),
            "head" => self.opts("", &[]),
            "tail" => self.opts("fF", &["--follow", "--follow=name", "--follow=descriptor"]),
            "sed" => self.sed_in_place().is_some(),
            // Dedicated parsers, literal arguments and possibility statements
            // do not rely on a default mode. Other commands need an explicit
            // option rule before we claim their ordinary action.
            "git" => self.git_command().is_some(),
            "rm" | "tee" | "find" | "curl" | "tar" | "awk" | "tr" | "cut" | "echo" | "printf"
            | "alias" | "env" | "printenv" => true,
            _ => self.opts("", &[]),
        }
    }
    fn gzip_inspect(&self) -> Option<&'static str> {
        let long = |name| self.operands().0.iter().any(|s| s == name);
        if (self.flag('t') || long("--test"))
            && self.opts("tqv", &["--test", "--quiet", "--verbose"])
        {
            Some("gzip 整合性検査")
        } else if (self.flag('l') || long("--list"))
            && self.opts("lqv", &["--list", "--quiet", "--verbose"])
        {
            Some("gzip 圧縮情報を表示")
        } else {
            None
        }
    }
    fn tee_effect(&self) -> &'static str {
        let (flags, paths) = self.operands();
        let unknown = "tee: 書き込み方法は不明";
        let mut append = false;
        let mut long = false;
        for flag in flags {
            match flag.as_str() {
                "--" => break,
                "--append" => {
                    long = true;
                    append = true;
                }
                "--ignore-interrupts" => long = true,
                _ if !flag.starts_with("--")
                    && flag[1..].chars().all(|c| matches!(c, 'a' | 'i')) =>
                {
                    append |= flag.contains('a')
                }
                _ => return unknown,
            }
        }
        if self.late_option() {
            return unknown;
        }
        match (paths.is_empty(), append, long) {
            (true, _, _) => "tee: 標準出力へ複製",
            (_, true, true) => "表示と追記（長いオプション対応時）",
            (_, true, false) => "表示と追記",
            (_, false, true) => "表示と上書き（長いオプション対応時）",
            _ => "表示と上書き",
        }
    }
    fn jq_opts(&self) -> bool {
        self.opts(
            "rRjncseSMa",
            &[
                "--raw-input",
                "--raw-output",
                "--null-input",
                "--compact-output",
                "--join-output",
                "--slurp",
            ],
        )
    }
    // The last operand of uniq can be an output path. sort -o/--output
    // consumes an option argument, not a normal input path. Do not infer
    // a pipeline type (in either direction) from a file-writing invocation.
    fn file_result(&self) -> bool {
        match self.executable() {
            "sort" => self.flag('o'),
            "uniq" => self.operands().1.len() >= 2,
            _ => false,
        }
    }
    pub(super) fn output(&self) -> Stream {
        if self.dynamic.is_some()
            || !self.understood_options()
            || self.file_result()
            || !self.redirects.is_empty()
        {
            return Stream::Unknown;
        }
        match self.executable() {
            "jq" if self.jq_opts() => {
                if self.flag('r')
                    || self.flag('j')
                    || self
                        .operands()
                        .0
                        .iter()
                        .any(|s| matches!(s.as_str(), "--raw-output" | "--join-output"))
                {
                    Stream::Text
                } else {
                    Stream::Json
                }
            }
            "ls" | "pwd" | "date" | "du" | "ps" | "wc" | "grep" | "sort" | "uniq" => Stream::Text,
            "gzip"
                if self.gzip_opts()
                    && !self.decompress()
                    && (self.stdout() || self.operands().1.is_empty()) =>
            {
                Stream::Gzip
            }
            _ => Stream::Unknown,
        }
    }
    pub(super) fn check(&self, upstream: Stream) -> &'static str {
        if self.dynamic.is_some()
            || !self.understood_options()
            || self.file_result()
            || !self.redirects.is_empty()
        {
            return "";
        }
        let (flags, args) = self.operands();
        let cmd = self.executable();
        if cmd == "jq" {
            if !self.jq_opts()
                || args.len() > 1
                || self.flag('n')
                || flags.iter().any(|s| s == "--null-input")
            {
                return "";
            }
            let raw = self.flag('R') || flags.iter().any(|s| s == "--raw-input");
            return match (upstream, raw) {
                (Stream::Gzip, false) => "[型注意: gzip → JSON] ",
                (Stream::Gzip, true) => "[型注意: gzip → テキスト] ",
                (Stream::Json, false) => "[JSON] ",
                (Stream::Text | Stream::Json, true) => "[テキスト] ",
                _ => "",
            };
        }
        if cmd == "gunzip" || cmd == "gzip" && self.decompress() {
            if !args.is_empty() || !self.gzip_opts() {
                return "";
            }
            return match upstream {
                Stream::Text => "[型注意: テキスト → gzip] ",
                Stream::Json => "[型注意: JSON → gzip] ",
                Stream::Gzip => "[gzip] ",
                _ => "",
            };
        }
        if matches!(cmd, "grep" | "rg")
            && (args.len() > 1 || !self.opts("ivncEwFx", &["--ignore-case", "--line-number"]))
            || matches!(cmd, "sort" | "uniq" | "wc") && !args.is_empty()
        {
            return "";
        }
        match (upstream, cmd) {
            (Stream::Gzip, "grep" | "rg" | "sort" | "uniq") => "[型注意: gzip → テキスト] ",
            (Stream::Text, "grep" | "rg" | "wc" | "sort" | "uniq")
                if !flags.iter().any(|f| f == "--binary") =>
            {
                "[テキスト] "
            }
            _ => "",
        }
    }
    pub(super) fn common(&self, command: &str) -> String {
        let (flags, args) = self.operands();
        let flag = |c| self.flag(c);
        let mut msg = match command {
            "ls" => {
                let mut s = String::from("一覧表示");
                if flag('a') || flag('A') || flags.iter().any(|v| v == "--all") {
                    s.push_str("・隠しファイルを含む");
                }
                if flag('l') {
                    s.push_str("・詳細");
                }
                if flag('R') {
                    s.push_str("・再帰");
                }
                if flag('h') {
                    s.push_str("・サイズ単位付き");
                }
                if args.is_empty() {
                    s.push_str("（現在のディレクトリ）");
                }
                s
            }
            "grep" | "rg" => {
                let mut s = String::from(if flag('v') {
                    "不一致行を抽出"
                } else {
                    "一致行を抽出"
                });
                if flag('i') {
                    s.push_str("・大小文字無視");
                }
                if flag('n') {
                    s.push_str("・行番号");
                }
                if command == "grep" && (flag('r') || flag('R')) {
                    s.push_str("・再帰");
                }
                if flag('c') {
                    s.push_str("・件数");
                }
                s
            }
            "curl" => {
                let writes = self.words.iter().skip(1).any(|s| {
                    s == "--output"
                        || s.starts_with("--output=")
                        || s == "--remote-name"
                        || (s.starts_with('-') && !s.starts_with("--") && s.contains(['o', 'O']))
                });
                return if writes {
                    "curl: 通信・ファイル書き込みの可能性"
                } else {
                    "curl: 通信の可能性"
                }
                .into();
            }
            "cat" => if flag('n') {
                "cat: 行番号付きで読み取り"
            } else {
                "cat: ファイル/標準入力を読み取り"
            }
            .into(),
            "mkdir" if flag('p') => "親を含めてディレクトリ作成".into(),
            "mkdir" => "ディレクトリ作成".into(),
            "rmdir" => "空ディレクトリ削除".into(),
            "cp" if flag('r') || flag('R') => "再帰コピー・上書きの可能性".into(),
            "cp" => "コピー・上書きの可能性".into(),
            "mv" => "移動・上書きの可能性".into(),
            "touch" => "作成または時刻変更".into(),
            "tee" => self.tee_effect().into(),
            "find" => return "検索・オプションにより実行/削除".into(),
            "sed" if self.sed_in_place() == Some(true) => return "ファイルを直接編集".into(),
            "sort" if self.file_result() => "並べ替えてファイルへ書き込み指定".into(),
            "uniq" if self.file_result() => "重複処理結果のファイル書き込み指定".into(),
            "sort" if flag('r') => "逆順に並べ替え".into(),
            "sort" => "並べ替え".into(),
            "wc" if flag('l') || flags.iter().any(|s| s == "--lines") => "行数を数える".into(),
            "wc" => "行・単語・バイト数".into(),
            "gzip" | "gunzip" => {
                let to_stdout = self.stdout() || args.is_empty() || args.iter().all(|s| s == "-");
                let decompress = command == "gunzip" || self.decompress();
                self.gzip_inspect()
                    .unwrap_or(match (decompress, to_stdout) {
                        (true, true) => "gzip 展開出力",
                        (true, false) => "gzip 展開・ファイル変更の可能性",
                        (false, true) => "gzip 圧縮出力",
                        (false, false) => "gzip 圧縮・ファイル変更の可能性",
                    })
                    .into()
            }
            "head" => "先頭を読む".into(),
            "tail"
                if flag('f')
                    || flag('F')
                    || flags
                        .iter()
                        .any(|s| s == "--follow" || s.starts_with("--follow=")) =>
            {
                "末尾を追跡・待機".into()
            }
            "tail" => "末尾を読む".into(),
            "pwd" => return "現在のディレクトリを表示".into(),
            "echo" | "printf" => return "引数を出力".into(),
            "cd" => "ディレクトリ変更".into(),
            "dirs" => "移動履歴を表示".into(),
            "jump" => "移動履歴からディレクトリ変更".into(),
            "gitprompt" => "Git 表示の設定".into(),
            "kubeprod" => "本番の Kubernetes context を登録・解除".into(),
            "kubealias" => "Kubernetes context の表示名を設定".into(),
            "kubeshow" => "Kubernetes 接続先の表示条件を設定".into(),
            "highlight" => "構文強調の設定".into(),
            "reload" => "現在の設定を .rushrc で置き換え".into(),
            "table" => "固定結果を表で表示".into(),
            "view" => "PNG の拡縮・横並び表示".into(),
            "session" if args.first().is_some_and(|s| s == "save") => {
                "全固定結果をファイルに保存".into()
            }
            "session" => "固定結果の復元・名前の重複不可".into(),
            "timeline" | "flow" => "セッションの実行記録を表示".into(),
            "ps" => "プロセス一覧".into(),
            "kill" => "シグナルを送信".into(),
            "sleep" => "指定時間待機".into(),
            "less" => "対話表示".into(),
            "date" => "日時の表示・設定".into(),
            "du" => "容量を集計".into(),
            "which" => "コマンドの場所を検索".into(),
            "uniq" => "隣接する重複行を処理".into(),
            "diff" => "差分表示".into(),
            "jq" => return "JSON を処理".into(),
            "awk" | "sed" | "tr" | "cut" => return "テキスト処理（式は未評価）".into(),
            "env" | "printenv" => return "環境の表示またはコマンド実行".into(),
            key if crate::settings::directive(key) => return "セッション設定を変更".into(),
            "git" => {
                let Some(cmd) = self.git_command() else {
                    return "Git 操作・作用不明".into();
                };
                return match cmd.first().map(String::as_str) {
                    Some("status" | "log" | "diff") if cmd.len() == 1 => {
                        "Git の状態・履歴・差分を表示"
                    }
                    Some("push" | "fetch" | "pull" | "clone") => "Git 通信・変更の可能性",
                    _ => "Git 操作・変更の可能性",
                }
                .into();
            }
            "wait" => "ジョブを待機".into(),
            "bg" => "バックグラウンド再開".into(),
            "pin-from" => return "再実行せずバイト列を固定（同名は置換）".into(),
            "pin" => return "コマンドを実行して結果を固定".into(),
            "pins" | "compare" | "recall" => "固定結果を表示".into(),
            "unpin" => "固定を解除".into(),
            "image" => return "画像入力・表示".into(),
            "tar" => return "アーカイブ操作・書き込みの可能性".into(),
            _ => return format!("{command:?}: 作用不明"),
        };
        if !args.is_empty() {
            let _ = write!(msg, " {args:?}");
        }
        msg
    }
}
