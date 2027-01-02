//! Inspect one literal Kubernetes invocation without expanding shell values.
use crate::{
    dispatch,
    settings::Aliases,
    word::{delimiter, scan},
};
use std::collections::BTreeSet;

#[derive(Default, Debug, PartialEq)]
pub(super) struct Overrides {
    pub(super) context: Option<String>,
    pub(super) namespace: Option<String>,
    pub(super) kubeconfig: Option<String>,
    pub(super) file: Option<String>,
    pub(super) helm: bool,
}

const MAX_BYTES: usize = 16 * 1024;

fn set(slot: &mut Option<String>, value: &str) -> Result<(), ()> {
    if slot.is_some()
        || value.is_empty()
        || value.starts_with(['-', '@', '~'])
        || value.contains(['$', '`', '*', '?', '['])
        || value.chars().any(char::is_control)
    {
        return Err(());
    }
    *slot = Some(value.to_owned());
    Ok(())
}

fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    let mut bytes = name.bytes();
    (bytes
        .next()
        .is_some_and(|b| b == b'_' || b.is_ascii_alphabetic())
        && bytes.all(|b| b == b'_' || b.is_ascii_alphanumeric()))
    .then_some((name, value))
}

enum Flag {
    Context,
    Namespace,
    File,
    NonTarget,
}

#[derive(Default)]
struct Stage {
    target: Overrides,
    relevant: bool,
    kubectl: bool,
    all_namespaces: bool,
    pending: Option<Flag>,
    env: bool,
    skip_operand: bool,
    ignore: bool,
    uncertain: bool,
}

impl Stage {
    // Assignment prefixes are also accepted for preview without an explicit env.
    fn prefix(&mut self, arg: &str) -> bool {
        if self.skip_operand {
            self.skip_operand = false;
        } else if let Some((name, value)) = assignment(arg) {
            match name {
                "KUBECONFIG" => self.uncertain |= set(&mut self.target.kubeconfig, value).is_err(),
                "HOME" | "HELM_KUBECONTEXT" | "HELM_NAMESPACE" | "HELM_KUBEAPISERVER" => {
                    self.uncertain = true
                }
                _ => {}
            }
        } else if self.env && arg.starts_with('-') {
            // Even after `env --`, the program bypasses Rush name resolution.
            self.uncertain |= arg != "--";
            self.skip_operand = matches!(arg, "-u" | "--unset" | "-C" | "--chdir");
        } else {
            return false;
        }
        true
    }

    fn word(&mut self, arg: &str, dynamic: bool) {
        if self.ignore {
            return;
        }
        if !self.relevant {
            if dynamic && self.env {
                self.uncertain = true;
                return;
            }
            if self.prefix(arg) {
                self.uncertain |= dynamic;
                return;
            }
            match arg.rsplit('/').next() {
                Some("env") => self.env = true,
                Some(app @ ("kubectl" | "helm" | "k9s")) => {
                    self.relevant = true;
                    self.kubectl = app == "kubectl";
                    self.target.helm = app == "helm";
                    self.uncertain |= dynamic;
                }
                _ => self.ignore = true,
            }
        } else if self.option(arg, dynamic).is_err() {
            self.uncertain = true;
            self.ignore = true;
        }
    }

    fn option(&mut self, arg: &str, dynamic: bool) -> Result<(), ()> {
        if dynamic {
            return Err(());
        }
        if let Some(flag) = self.pending.take() {
            return self.value(flag, arg);
        }
        if arg == "--" {
            self.ignore = true;
            return Ok(());
        }
        if !arg.starts_with('-') {
            return Ok(());
        }
        let (flag, value) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        let field = match flag {
            "--context" if !self.target.helm => Flag::Context,
            "--kube-context" if self.target.helm => Flag::Context,
            "-n" | "--namespace" => Flag::Namespace,
            "--kubeconfig" => Flag::File,
            "-A" | "--all-namespaces" if self.kubectl => {
                self.all_namespaces = match value.unwrap_or("true") {
                    "1" | "t" | "T" | "true" | "True" | "TRUE" => true,
                    "0" | "f" | "F" | "false" | "False" | "FALSE" => false,
                    _ => return Err(()),
                };
                return Ok(());
            }
            "-o" | "--output" | "-l" | "--selector" | "-L" | "--label-columns"
            | "--field-selector" | "--sort-by" | "-v" | "--v"
                if self.kubectl =>
            {
                Flag::NonTarget
            }
            // Only value-taking shorthands own the entire attached suffix.
            _ if self.kubectl && matches!(arg.get(..2), Some("-o" | "-l" | "-L" | "-v")) => {
                return self.value(Flag::NonTarget, &arg[2..]);
            }
            "-s" | "--server" | "--cluster" | "--kube-apiserver" | "--all-namespaces" | "-A"
            | "--context" | "--kube-context" => return Err(()),
            _ if arg.starts_with("-n") => return self.value(Flag::Namespace, &arg[2..]),
            // A cluster can hide -s, -A or -n. Do not guess option arities.
            _ if !flag.starts_with("--") && flag.len() > 2 => return Err(()),
            _ if flag.contains(['$', '@', '`', '*', '?', '[']) => return Err(()),
            _ if [
                "--context",
                "--kube",
                "--namespace",
                "--server",
                "--cluster",
                "--all-namespaces",
            ]
            .iter()
            .any(|prefix| flag.starts_with(*prefix)) =>
            {
                return Err(());
            }
            _ => return Ok(()),
        };
        if let Some(value) = value {
            self.value(field, value)
        } else {
            self.pending = Some(field);
            Ok(())
        }
    }

    fn value(&mut self, field: Flag, value: &str) -> Result<(), ()> {
        let slot = match field {
            Flag::Context => &mut self.target.context,
            Flag::Namespace => &mut self.target.namespace,
            Flag::File => &mut self.target.file,
            Flag::NonTarget => {
                if value.is_empty() || value.starts_with('-') {
                    return Err(());
                }
                return Ok(());
            }
        };
        set(slot, value)
    }
}

pub(super) fn parse(
    line: &str,
    aliases: &Aliases,
    functions: &BTreeSet<String>,
) -> Option<Result<Overrides, ()>> {
    let prefix = &line[..line.floor_char_boundary(MAX_BYTES.min(line.len()))];
    let mut input = prefix.chars().peekable();
    let mut alias_budget = MAX_BYTES;
    let mut preceding = false;
    let mut result = None;
    let mut stage = Stage::default();
    let mut redirect = false;
    loop {
        let ch = input.peek().copied();
        if ch.is_none_or(delimiter) {
            input.next();
            match ch {
                Some(' ' | '\t') => continue,
                Some('>') if input.clone().take(2).eq("&1".chars()) => {
                    input.nth(1);
                    continue;
                }
                Some('<' | '>') => {
                    redirect = true;
                    continue;
                }
                _ => {}
            }
            if stage.relevant {
                if result.is_some()
                    || preceding
                    || stage.uncertain
                    || stage.pending.is_some()
                    || redirect
                    || line.len() > MAX_BYTES
                {
                    return Some(Err(()));
                }
                // kubectl ignores -n when the final --all-namespaces value is true.
                if stage.all_namespaces {
                    stage.target.namespace = Some("all namespaces".into());
                }
                result = Some(Ok(stage.target));
            }
            let Some(op) = ch else {
                return result;
            };
            // A previous command (unlike a pipeline peer) may change the session.
            preceding |= op != '|' || input.next_if_eq(&'|').is_some();
            stage = Stage::default();
            redirect = false;
            continue;
        }
        let Ok(word) = scan(&mut input, false, delimiter) else {
            return (stage.relevant || result.is_some()).then_some(Err(()));
        };
        if redirect {
            redirect = false;
            continue;
        }
        let arg = word.value.as_str();
        if stage.pending.is_some()
            && matches!(word.source.as_str(), "1" | "2")
            && input.peek() == Some(&'>')
        {
            return Some(Err(()));
        }
        if !stage.relevant && !stage.ignore && !stage.env && assignment(arg).is_none() {
            let decision = dispatch::resolve(arg, aliases, |name| functions.contains(name));
            if decision.target != dispatch::Target::External {
                stage.ignore = true;
                continue;
            }
            if let Some(words) = decision.replacement {
                // Alias argv is already tokenized. Never lex it as shell source.
                for token in words {
                    let Some(left) = alias_budget.checked_sub(token.len() + 1) else {
                        return Some(Err(()));
                    };
                    alias_budget = left;
                    stage.word(token, false);
                    if stage.ignore {
                        break;
                    }
                }
                continue;
            }
        }
        stage.word(
            arg,
            word.is_value()
                || (!word.literal && (arg.starts_with("...$") || arg.contains(['*', '?']))),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(line: &str) -> Option<Result<Overrides, ()>> {
        parse(line, &Aliases::new(), &BTreeSet::new())
    }

    #[test]
    fn dispatches_once_and_respects_shadowing() {
        let aliases = Aliases::from([
            ("k".into(), vec!["kubectl".into()]),
            (
                "kubectl".into(),
                vec!["kubectl".into(), "--context".into(), "prod-west".into()],
            ),
            ("helm".into(), vec!["echo".into(), "k9s".into()]),
        ]);
        let functions = BTreeSet::new();
        assert_eq!(
            parse("k get pods", &aliases, &functions),
            preview("kubectl get pods")
        );
        assert_eq!(
            parse("kubectl -nx", &aliases, &functions),
            preview("kubectl --context prod-west -nx")
        );
        assert_eq!(
            parse("kubectl --context dev", &aliases, &functions),
            Some(Err(()))
        );
        assert_eq!(parse("helm ls", &aliases, &functions), None);
        let functions = BTreeSet::from(["kubectl".to_owned()]);
        assert_eq!(parse("kubectl", &aliases, &functions), None);
        assert_eq!(parse("k", &aliases, &functions), None);
        assert_eq!(
            parse("env kubectl", &aliases, &functions),
            preview("kubectl")
        );
    }

    #[test]
    fn alias_tokens_are_not_shell_source() {
        let aliases = Aliases::from([(
            "h".into(),
            vec!["helm".into(), "--kube-context".into(), "a | k9s".into()],
        )]);
        assert_eq!(
            parse("h list", &aliases, &BTreeSet::new()),
            preview("helm --kube-context 'a | k9s' list")
        );
        let aliases = Aliases::from([("k".into(), vec!["kubectl".into(), "x".repeat(MAX_BYTES)])]);
        assert_eq!(parse("k", &aliases, &BTreeSet::new()), Some(Err(())));
    }

    #[test]
    fn config_prefixes_and_literal_argv() {
        for line in ["env KUBECONFIG=other kubectl", "KUBECONFIG=other kubectl"] {
            assert_eq!(
                preview(line),
                Some(Ok(Overrides {
                    kubeconfig: Some("other".into()),
                    ..Overrides::default()
                }))
            );
        }
        assert_eq!(
            preview("helm list"),
            Some(Ok(Overrides {
                helm: true,
                ..Overrides::default()
            }))
        );
        assert_eq!(
            preview("kubectl '...$opts' -- ...$more"),
            preview("kubectl")
        );
        assert_eq!(preview("kubectl get pods && echo ok"), preview("kubectl"));
    }

    #[test]
    fn only_program_positions_count() {
        for line in [
            "echo kubectl -nprod",
            "echo 'a | helm list'",
            "cat >k9s",
            "KUBECONFIG=x unrelated",
        ] {
            assert_eq!(preview(line), None, "{line}");
        }
    }

    #[test]
    fn overrides_belong_to_their_stage() {
        let line = "KUBECONFIG=old cat | env X=y KUBECONFIG='a b:c' /bin/helm --kube-context=dev -napps --kubeconfig 'one file' | grep --context=3";
        assert_eq!(
            preview(line),
            Some(Ok(Overrides {
                context: Some("dev".into()),
                namespace: Some("apps".into()),
                kubeconfig: Some("a b:c".into()),
                file: Some("one file".into()),
                helm: true,
            }))
        );
    }

    #[test]
    fn stop_at_double_dash() {
        for ns in ["-n blue", "-n=blue", "--namespace=blue", "--namespace blue"] {
            let line = format!("kubectl --context 'my cluster' {ns} exec pod -- helm -nother");
            assert_eq!(
                preview(&line),
                Some(Ok(Overrides {
                    context: Some("my cluster".into()),
                    namespace: Some("blue".into()),
                    ..Overrides::default()
                }))
            );
        }
        assert_eq!(preview("k9s"), Some(Ok(Overrides::default())));
    }

    #[test]
    fn kubectl_display_and_selector_options_preserve_context() {
        for args in [
            "-ojson",
            "-o wide",
            "-o=json",
            "--output yaml",
            "--output=json",
            "-lapp=web -Lapp,env -v6",
            "-l app=web -L env --sort-by=.metadata.name",
            "--selector app=web --field-selector=status.phase=Running --label-columns env",
            "-A=false",
        ] {
            let line = format!("kubectl --context prod-west get pods {args}");
            assert_eq!(
                preview(&line),
                Some(Ok(Overrides {
                    context: Some("prod-west".into()),
                    ..Overrides::default()
                })),
                "{line}"
            );
        }
    }

    #[test]
    fn kubectl_all_namespaces_overrides_namespace_in_either_order() {
        for (args, namespace) in [
            ("-A", "all namespaces"),
            ("--all-namespaces -n apps", "all namespaces"),
            ("-napps -A=true -ojson", "all namespaces"),
            ("--all-namespaces=1", "all namespaces"),
            ("-A -napps --all-namespaces=false", "apps"),
            ("-A=0 -n apps", "apps"),
        ] {
            let line = format!("kubectl --context prod-west get pods {args}");
            assert_eq!(
                preview(&line),
                Some(Ok(Overrides {
                    context: Some("prod-west".into()),
                    namespace: Some(namespace.into()),
                    ..Overrides::default()
                })),
                "{line}"
            );
        }
    }

    #[test]
    fn unknown_is_not_the_default_target() {
        for line in [
            "kubectl | helm",
            "k9s -n",
            "helm --namespace=",
            "kubectl --context --namespace x",
            "kubectl --context 'open",
            "kubectl --kubeconfig=$FILE",
            "KUBECONFIG=$PATHS kubectl",
            "kubectl -n @pin",
            "helm -na -nb",
            "kubectl -n | cat",
            "kubectl --context 2>errors",
            "env -u KUBECONFIG kubectl",
            "env HOME=/other kubectl",
            "env -i helm list",
            "env KUBECONFIG= kubectl",
            "env $opts kubectl",
            "cd /tmp && kubectl",
            "reload || helm",
            "kubectl ...$opts",
            "kubectl *",
            "kubectl -s https://other",
            "kubectl -shttps://other",
            "kubectl --server=x",
            "kubectl -inother",
            "kubectl -ojson -sother",
            "kubectl -o -s other",
            "kubectl --selector --context prod",
            "kubectl -l",
            "kubectl -Asother",
            "kubectl -wsother",
            "kubectl -A=maybe",
            "kubectl --all-namespaces=",
            "kubectl -A -na -nb",
            "helm list -A",
            "k9s -ojson",
            "kubectl --cont$flag dev",
            "helm --context dev",
            "kubectl --kube-context dev",
            "k9s --kube-context dev",
        ] {
            assert_eq!(preview(line), Some(Err(())), "{line}");
        }
        assert_eq!(
            preview(&format!("kubectl {}", "猫".repeat(MAX_BYTES))),
            Some(Err(()))
        );
    }
}
