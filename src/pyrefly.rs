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
    /// pyrefly's hover-text `detail` (first overload, parameter names only).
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
        let params = param_names(completion.detail.as_deref()?, &completion.label)?;
        let name = completion.label;
        Some(CodeLabel {
            spans: vec![
                CodeLabelSpan::literal(name.clone(), Some("function".into())),
                CodeLabelSpan::literal(format!("({})", params.join(", ")), Some("comment".into())),
            ],
            filter_range: (0..name.len()).into(),
            code: String::new(),
        })
    }
}

/// Parameter names of the first `def <name>(...)` in `detail`, with `*`/`**`
/// stripped and bare `*` / `/` separators dropped.
fn param_names(detail: &str, name: &str) -> Option<Vec<String>> {
    let start = detail.find(&format!("def {name}("))? + 5 + name.len();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut cur = String::new();
    let mut parts = Vec::new();
    for c in detail[start..].chars() {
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
                parts.push(cur);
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
    Some(
        parts
            .iter()
            .filter_map(|p| {
                let head = p.split([':', '=']).next()?.trim().trim_start_matches('*');
                (!head.is_empty() && head != "/").then(|| head.to_string())
            })
            .collect(),
    )
}

register_extension!(Pyrefly);

#[cfg(test)]
mod tests {
    use super::param_names;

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
