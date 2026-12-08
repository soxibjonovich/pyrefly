use zed_extension_api::{
    lsp::{Completion, CompletionKind}, register_extension, serde_json, CodeLabel, CodeLabelSpan, settings::LspSettings, Command, Extension, LanguageServerId,
    Result, Worktree,
};

/// Zed ships a builtin `pyrefly` server, so this one is registered as
/// `pyrefly-compact`; it still reads the user's `lsp.pyrefly` settings.
const SETTINGS_KEY: &str = "pyrefly";

struct Pyrefly;

impl Extension for Pyrefly {
    fn new() -> Self {
        Self {}
    }

    fn language_server_command(
        &mut self,
        _language_server_id: &LanguageServerId,
        worktree: &Worktree,
    ) -> Result<Command> {
        let env = worktree.shell_env();

        if let Ok(lsp_settings) = LspSettings::for_worktree(SETTINGS_KEY, worktree) {
            if let Some(binary) = lsp_settings.binary {
                if let Some(path) = binary.path {
                    let args = binary.arguments.unwrap_or(vec!["lsp".to_string()]);
                    return Ok(Command {
                        command: path,
                        args,
                        env,
                    });
                }
            }
        }

        let path = worktree
            .which("pyrefly")
            .ok_or_else(|| "pyrefly must be installed and available in $PATH.".to_string())?;
        Ok(Command {
            command: path,
            args: vec!["lsp".to_string()],
            env: env,
        })
    }

    // ref https://github.com/zed-industries/zed/blob/main/extensions/ruff/src/ruff.rs
    fn language_server_initialization_options(
        &mut self,
        _language_server_id: &LanguageServerId,
        worktree: &Worktree,
    ) -> Result<Option<serde_json::Value>> {
        let settings = LspSettings::for_worktree(SETTINGS_KEY, worktree)
            .ok()
            .and_then(|lsp_settings| lsp_settings.initialization_options.clone())
            .unwrap_or_default();
        Ok(Some(settings))
    }
    fn language_server_workspace_configuration(
        &mut self,
        _language_server_id: &LanguageServerId,
        worktree: &Worktree,
    ) -> Result<Option<serde_json::Value>> {
        let settings = LspSettings::for_worktree(SETTINGS_KEY, worktree)
            .ok()
            .and_then(|lsp_settings| lsp_settings.settings.clone())
            .unwrap_or_default();
        Ok(Some(settings))
    }

    /// PyCharm-style row: `acl_cat(self, category, kwargs)` built from
    /// pyrefly's hover-text `detail` (first overload, parameter names only),
    /// followed by the return type when it says something (not Unknown/None).
    fn label_for_completion(
        &self,
        _language_server_id: &LanguageServerId,
        completion: Completion,
    ) -> Option<CodeLabel> {
        if !matches!(
            completion.kind,
            Some(CompletionKind::Method | CompletionKind::Function | CompletionKind::Constructor)
        ) {
            return None;
        }
        let (params, ret) = signature(completion.detail.as_deref()?, &completion.label)?;
        let name = completion.label;
        let mut spans = vec![
            CodeLabelSpan::literal(name.clone(), Some("function".into())),
            CodeLabelSpan::literal(format!("({})", params.join(", ")), Some("hint".into())),
        ];
        if let Some(ret) = ret {
            spans.push(CodeLabelSpan::literal(format!("  {ret}"), Some("type".into())));
        }
        Some(CodeLabel {
            spans,
            filter_range: (0..name.len()).into(),
            code: String::new(),
        })
    }
}

const MAX_RETURN_CHARS: usize = 30;

/// Parameter names and return type of the first `def <name>(...)` in `detail`.
/// Names lose `*`/`**`; bare `*` / `/` separators are dropped. The return type
/// is omitted when Unknown or None and cut to `MAX_RETURN_CHARS` with `…`.
fn signature(detail: &str, name: &str) -> Option<(Vec<String>, Option<String>)> {
    let start = detail.find(&format!("def {name}("))? + 5 + name.len();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut cur = String::new();
    let mut parts = Vec::new();
    let mut end = None;
    for (i, c) in detail[start..].char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            cur.push(c);
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' if depth == 0 => {
                parts.push(std::mem::take(&mut cur));
                end = Some(start + i + 1);
                break;
            }
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    let params = parts
        .iter()
        .filter_map(|p| {
            let head = p.split([':', '=']).next()?.trim().trim_start_matches('*');
            (!head.is_empty() && head != "/").then(|| head.to_string())
        })
        .collect();
    Some((params, return_type(&detail[end?..])))
}

/// `-> T: ...` → `T`, cutting at the first top-level `:` outside quotes.
fn return_type(rest: &str) -> Option<String> {
    let rest = rest.trim_start().strip_prefix("->")?;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut cut = rest.len();
    for (i, c) in rest.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth = depth.saturating_sub(1),
            (None, ':') if depth == 0 => {
                cut = i;
                break;
            }
            _ => {}
        }
    }
    let ret = rest[..cut].split_whitespace().collect::<Vec<_>>().join(" ");
    if ret.is_empty() || ret == "Unknown" || ret == "None" {
        return None;
    }
    Some(if ret.chars().count() > MAX_RETURN_CHARS {
        ret.chars().take(MAX_RETURN_CHARS - 1).chain(['…']).collect()
    } else {
        ret
    })
}

register_extension!(Pyrefly);

#[cfg(test)]
mod tests {
    use super::signature;

    fn param_names(d: &str, n: &str) -> Option<Vec<String>> {
        signature(d, n).map(|(p, _)| p)
    }

    fn ret(d: &str, n: &str) -> Option<String> {
        signature(d, n)?.1
    }

    #[test]
    fn return_types() {
        let d = "\n@overload\ndef acl_cat(\n    self: S,\n    c: str\n) -> list[bytes | str]: ...\ndef acl_cat(\n    self: A) -> Awaitable[X]: ...";
        assert_eq!(ret(d, "acl_cat").as_deref(), Some("list[bytes | str]"));
        assert_eq!(ret("def run(\n    self: Svc,\n    x: Unknown\n) -> Unknown: ...", "run"), None);
        assert_eq!(ret("def f() -> None: ...", "f"), None);
        assert_eq!(ret("def f() -> dict[str, Literal['a:b']]: ...", "f").as_deref(), Some("dict[str, Literal['a:b']]"));
        let long = ret("def f() -> dict[str, list[tuple[int, int, int, int]]]: ...", "f").unwrap();
        assert_eq!((long.chars().count(), long.ends_with('…')), (30, true));
    }

    #[test]
    fn overload_and_separators() {
        let d = "\n@overload\ndef acl_cat(\n    self    : SyncClientProtocol,\n    category: str | None = None,\n    **kwargs: Unknown\n) -> list[bytes | str]: ...\ndef acl_cat(\n    self: Async) -> X: ...";
        assert_eq!(param_names(d, "acl_cat").unwrap(), ["self", "category", "kwargs"]);
        let d = "def f(a: dict[str, int] = {'x,': (1, 2)}, /, *args: int, *, b=')') -> None: ...";
        assert_eq!(param_names(d, "f").unwrap(), ["a", "args", "b"]);
        assert_eq!(param_names("def g() -> None: ...", "g").unwrap(), Vec::<String>::new());
        assert!(param_names("bool", "x").is_none());
    }
}
