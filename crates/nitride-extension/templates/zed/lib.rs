use std::collections::BTreeMap;
use zed::settings::{CommandSettings, LspSettings};
use zed_extension_api as zed;

mod description;
use description::{ARGUMENTS, ID, PROGRAM};

struct Extension;

impl zed::Extension for Extension {
    fn new() -> Self {
        Self
    }

    fn language_server_command(
        &mut self,
        id: &zed::LanguageServerId,
        worktree: &zed::Worktree,
    ) -> zed::Result<zed::Command> {
        let settings = LspSettings::for_worktree(id.as_ref(), worktree)?;
        server_command(
            settings.binary,
            worktree.which(PROGRAM),
            worktree.shell_env(),
        )
    }

    fn language_server_initialization_options(
        &mut self,
        id: &zed::LanguageServerId,
        worktree: &zed::Worktree,
    ) -> zed::Result<Option<zed::serde_json::Value>> {
        let settings = LspSettings::for_worktree(id.as_ref(), worktree)?;
        Ok(Some(options(settings.initialization_options)))
    }
}

/// The settings' options. The server formats nothing unless they ask for it:
/// another server may format the same files.
fn options(settings: Option<zed::serde_json::Value>) -> zed::serde_json::Value {
    let mut options = settings.unwrap_or_else(|| zed::serde_json::json!({}));
    if let Some(options) = options.as_object_mut() {
        options.entry("formatting").or_insert(false.into());
    }
    options
}

/// The program in the settings, else the one on PATH.
fn server_command(
    binary: Option<CommandSettings>,
    on_path: Option<String>,
    shell_env: zed::EnvVars,
) -> zed::Result<zed::Command> {
    let binary = binary.unwrap_or(CommandSettings {
        path: None,
        arguments: None,
        env: None,
    });
    let command = binary
        .path
        .filter(|path| !path.trim().is_empty())
        .or(on_path)
        .ok_or_else(|| {
            format!("Cannot find {PROGRAM} in PATH. Install it, or set lsp.{ID}.binary.path in Zed's settings.")
        })?;
    let mut env: BTreeMap<_, _> = shell_env.into_iter().collect();
    env.extend(binary.env.unwrap_or_default());
    Ok(zed::Command {
        command,
        args: binary
            .arguments
            .unwrap_or_else(|| ARGUMENTS.iter().map(|a| a.to_string()).collect()),
        env: env.into_iter().collect(),
    })
}

zed::register_extension!(Extension);

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(path: Option<&str>, arguments: Option<&[&str]>) -> Option<CommandSettings> {
        Some(CommandSettings {
            path: path.map(str::to_owned),
            arguments: arguments.map(|a| a.iter().map(|a| a.to_string()).collect()),
            env: Some([("MODE".into(), "settings".into())].into()),
        })
    }

    #[test]
    fn the_program_on_path_runs_with_the_shell_environment() {
        let env = vec![("MODE".to_owned(), "shell".to_owned())];
        let command = server_command(None, Some("/my tools/server".into()), env.clone()).unwrap();
        assert_eq!(command.command, "/my tools/server");
        assert_eq!(command.args, ARGUMENTS);
        assert_eq!(command.env, env);
    }

    #[test]
    fn the_settings_come_first() {
        let env = vec![("MODE".to_owned(), "shell".to_owned())];
        let on_path = || Some("/tools/server".to_owned());
        let set = settings(Some("/my tools/other"), Some(&["--flag"]));
        let command = server_command(set, on_path(), env).unwrap();
        assert_eq!(command.command, "/my tools/other");
        assert_eq!(command.args, ["--flag"]);
        assert_eq!(command.env, [("MODE".to_owned(), "settings".to_owned())]);
        let blank = server_command(settings(Some(" "), None), on_path(), vec![]).unwrap();
        assert_eq!(blank.command, "/tools/server");
        assert_eq!(blank.args, ARGUMENTS);
    }

    #[test]
    fn formatting_is_off_unless_the_settings_ask_for_it() {
        use zed::serde_json::json;
        assert_eq!(options(None), json!({"formatting": false}));
        assert_eq!(
            options(Some(json!({"languageVersion": "One"}))),
            json!({"languageVersion": "One", "formatting": false})
        );
        let set = json!({"formatting": true});
        assert_eq!(options(Some(set.clone())), set);
    }

    #[test]
    fn a_missing_program_names_the_setting() {
        let error = server_command(None, None, vec![]).err().unwrap();
        assert!(error.contains(PROGRAM));
        assert!(error.contains(&format!("lsp.{ID}.binary.path")));
    }
}
