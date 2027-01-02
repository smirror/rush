//! Snapshot session names before readline. An empty match in a typed position
//! is final: falling back to files can insert a name of the wrong kind.
use super::{Edit, Live};
use crate::{
    completion,
    language::{self, Binding, Language},
    timeline::Timeline,
    workspace::Workspace,
};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Candidates {
    pins: Vec<String>,
    numbers: Vec<String>,
    jobs: Vec<String>,
    values: BTreeMap<String, Binding>,
}

impl Candidates {
    pub(super) fn pin_slot(&self, name: &str) -> Result<(), String> {
        Workspace::validate_slot(name, self.pins.len(), self.pins.iter().any(|n| n == name))
    }
}

impl Live {
    pub(crate) fn refresh(
        &mut self,
        language: &Language,
        workspace: &Workspace,
        timeline: &Timeline,
        pending: impl Fn(usize) -> bool,
    ) {
        self.functions = language.function_names().cloned().collect();
        let mut snapshot = Candidates::default();
        snapshot.pins.extend(workspace.names().cloned());
        snapshot.numbers.extend(timeline.numbers());
        for (name, ty) in language.bindings() {
            match ty {
                Binding::Job(id) if pending(id) => snapshot.jobs.push(name.clone()),
                Binding::Job(_) => (),
                _ => {
                    snapshot.values.insert(name.clone(), ty);
                }
            }
        }
        snapshot.jobs.sort();
        self.typed = snapshot;
    }
}

type Matches = (usize, Vec<String>);
fn choices(pos: usize, prefix: &str, names: impl IntoIterator<Item = impl AsRef<str>>) -> Matches {
    let mut found = names
        .into_iter()
        .filter(|s| completion::matches_name(s.as_ref(), prefix))
        .take(super::MAX_CANDIDATES)
        .map(|s| s.as_ref().to_owned())
        .collect::<Vec<_>>();
    completion::rank(prefix, &mut found);
    (
        if found.is_empty() {
            pos
        } else {
            pos - prefix.len()
        },
        found,
    )
}

impl Candidates {
    fn fields(&self, token: &str, pos: usize, bytes_only: bool) -> Option<Matches> {
        let (name, field) = token.split_once('.')?;
        language::identifier(name).ok()?;
        let kind = self.values.get(name);
        let (prefix, names): (&str, &[&str]) = match kind {
            Some(Binding::Result) if bytes_only => (field, &["stdout", "stderr"]),
            Some(Binding::Result) if !field.contains('.') => (
                field,
                &[
                    "status", "duration", "stdout", "stderr", "stages", "statuses", "len()",
                    "bytes()", "text()", "lines()", "paths0()", "json()",
                ],
            ),
            Some(Binding::Result | Binding::Bytes) if !bytes_only => {
                let prefix = match field.split_once('.') {
                    Some(("stdout" | "stderr" | "bytes()", p))
                        if kind == Some(&Binding::Result) =>
                    {
                        p
                    }
                    _ => field,
                };
                (
                    prefix,
                    &[
                        "len()", "bytes()", "text()", "lines()", "paths0()", "json()",
                    ],
                )
            }
            _ => (field, &[]),
        };
        Some(choices(pos, prefix, names))
    }

    // Replace only the identifier. A miss is still a reference, not a path.
    fn reference(&self, prefix: &str, pos: usize, stdin: bool) -> Matches {
        if prefix.contains('.') {
            let (at, mut names) = self.fields(prefix, pos, false).unwrap_or((pos, vec![]));
            if stdin {
                names.retain(|name| matches!(name.as_str(), "stdout" | "stderr" | "bytes()"));
            }
            return (if names.is_empty() { pos } else { at }, names);
        }
        let names = self
            .values
            .range(prefix.to_owned()..)
            .take_while(|(name, _)| name.starts_with(prefix))
            .filter(|(_, kind)| !stdin || matches!(kind, Binding::Bytes | Binding::Result))
            .map(|(name, _)| name);
        choices(pos, prefix, names)
    }

    pub(super) fn statement(&self, line: &str, pos: usize) -> Option<Matches> {
        let space = [' ', '\t'];
        let (head, tail) = line.trim_start_matches(space).split_once(space)?;
        let rest = tail.trim_start_matches(space);
        let jobs = |args: &str| choices(pos, args.strip_prefix('$').unwrap_or(args), &self.jobs);
        let expr = match head {
            "await" | "cancel" => return Some(jobs(rest)),
            "let" => {
                let (name, rhs) = rest.split_once('=')?;
                language::identifier(name.trim_matches(space)).ok()?;
                rhs.trim_start_matches(space)
            }
            "for" => {
                let (name, tail) = rest.split_once(space)?;
                language::identifier(name).ok()?;
                let ("in", rhs) = tail.trim_start_matches(space).split_once(space)? else {
                    return None;
                };
                rhs.trim_start_matches(space)
            }
            "if" | "try:" => rest,
            _ => return None,
        };
        if head != "for"
            && let Some(("await" | "cancel", args)) = expr.split_once(space)
        {
            return Some(jobs(args.trim_start_matches(space)));
        }
        if head == "try:" || expr.contains(space) {
            return None;
        }
        if let Some(prefix) = expr.strip_prefix('$') {
            return Some(self.reference(prefix, pos, false));
        }
        self.fields(expr, pos, false)
    }

    pub(super) fn argument(&self, edit: &Edit<'_>, pos: usize) -> Option<Matches> {
        let prefix = edit.prefix;
        if let Some(name) = prefix
            .strip_prefix('$')
            .or_else(|| prefix.strip_prefix("...$"))
        {
            if edit.stage.words.is_empty() || (prefix.starts_with('.') && edit.redirect.is_some()) {
                return Some((pos, vec![]));
            }
            return Some(self.reference(name, pos, matches!(edit.redirect, Some(("<<<", _)))));
        }
        if edit.redirect.is_some() {
            return None;
        }
        let words = &edit.stage.words;
        Some(match (words.first()?.as_str(), words.len()) {
            ("table" | "recall" | "unpin", 1) => choices(pos, prefix, &self.pins),
            ("table", 2) => choices(pos, prefix, ["json", "csv"]),
            ("flow", 1) => choices(pos, prefix, &self.numbers),
            ("pin-from", 2) => self.fields(prefix, pos, true).unwrap_or((pos, vec![])),
            ("table" | "flow" | "recall" | "unpin" | "pin-from", _) => (pos, Vec::new()),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyline::{Context, completion::Completer, history::DefaultHistory};

    #[test]
    fn session_names_follow_the_current_stage_and_reference_context() {
        let mut live = Live::default();
        live.functions.insert("demo_run".into());
        live.aliases.insert("demo_run".into(), vec!["echo".into()]);
        live.typed.values.insert("demo_arg".into(), Binding::Data);
        live.typed.values.insert("demo_raw".into(), Binding::Bytes);
        let h = DefaultHistory::new();
        let c = Context::new(&h);
        for (line, prefix, want) in [
            ("demo_", "demo_", "demo_run"),
            ("echo 猫\n  echo x | demo_", "demo_", "demo_run"),
            ("let x = (demo_", "demo_", "demo_run"),
            ("let x = (demo_run $demo_a", "demo_a", "demo_arg"),
            ("let x=$demo_a", "demo_a", "demo_arg"),
            ("for item in $demo_a", "demo_a", "demo_arg"),
            ("if $demo_a", "demo_a", "demo_arg"),
            ("cat ...$demo_a", "demo_a", "demo_arg"),
            ("cat <$demo_a", "demo_a", "demo_arg"),
            ("cat <<< $demo_", "demo_", "demo_raw"),
        ] {
            assert_eq!(
                live.complete(line, line.len(), &c).unwrap(),
                (line.len() - prefix.len(), vec![want.to_owned()]),
                "{line}"
            );
        }
        for line in [
            "echo demo_",
            "demo_run demo_",
            "$demo_a",
            "echo '$demo_a'",
            r"echo \$demo_a",
            "echo pre$demo_a",
            "echo $demo_arg.tex",
            "await $demo_a",
            "fn demo_",
            "# demo_",
            "let x = 'demo_",
            "cat <<< $demo_a",
        ] {
            assert_eq!(
                live.complete(line, line.len(), &c).unwrap(),
                (line.len(), vec![]),
                "{line}"
            );
        }
        live.typed
            .values
            .insert("demo_result".into(), Binding::Result);
        let line = "demo_run $demo_result.dur";
        assert_eq!(
            live.complete(line, line.len(), &c).unwrap(),
            (line.len() - 3, vec!["duration".to_owned()])
        );
    }

    #[test]
    fn session_name_limits_apply_before_insertion() {
        let mut live = Live::default();
        let h = DefaultHistory::new();
        let c = Context::new(&h);
        for i in 0..120 {
            live.typed.values.insert(format!("many{i}"), Binding::Data);
            live.functions.insert(format!("many{i}"));
        }
        for line in ["echo $many", "many", "let x = $many"] {
            assert_eq!(live.complete(line, line.len(), &c).unwrap().1.len(), 100);
        }
        live.budget = std::time::Duration::ZERO;
        for line in ["echo $many", "many", "let x = $many"] {
            assert!(live.complete(line, line.len(), &c).unwrap().1.is_empty());
        }
    }

    #[test]
    fn typed_positions_do_not_fall_back_to_file_candidates() {
        let mut live = Live::default();
        live.typed.pins.push("rows".into());
        live.typed.jobs.push("job".into());
        live.typed.numbers.push("22".into());
        live.typed.values.insert("r".into(), Binding::Result);
        let h = DefaultHistory::new();
        let c = Context::new(&h);
        for (s, prefix, want) in [
            ("table ro", "ro", "rows"),
            ("flow 2", "2", "22"),
            ("let x = await jo", "jo", "job"),
            ("await jo", "jo", "job"),
            ("let x=r.tex", "tex", "text()"),
            ("echo $r.dur", "dur", "duration"),
            ("let x=r.stderr.len", "len", "len()"),
            ("pin-from p r.stde", "stde", "stderr"),
        ] {
            let line = format!("echo 犬\n{s}");
            assert_eq!(
                live.complete(&line, line.len(), &c).unwrap(),
                (line.len() - prefix.len(), vec![want.to_owned()]),
                "{s}"
            );
        }
        for s in [
            "table 'ro",
            "let x = 'r.tex",
            "echo '$r.dur",
            "let x = missing.tex",
            "flow 3",
            "await done",
            "let x = (echo ok).tex",
            "let x = (echo $r.tex",
        ] {
            assert!(live.complete(s, s.len(), &c).unwrap().1.is_empty(), "{s}");
        }
    }
}
