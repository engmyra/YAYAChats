//! How to add natizap to the agents people use most: the command to run or
//! the configuration to paste, naming this natizap's executable.

use std::path::Path;

use serde_json::json;

/// An agent natizap shows how to set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Agent {
    ClaudeCode,
    Codex,
    GeminiCli,
    ClaudeDesktop,
    Cursor,
    VsCode,
}

/// How to add natizap to one agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Setup {
    /// Where the snippet goes.
    pub(crate) place: &'static str,
    /// The command or configuration.
    pub(crate) snippet: String,
}

impl Agent {
    pub(crate) const ALL: [Self; 6] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::GeminiCli,
        Self::ClaudeDesktop,
        Self::Cursor,
        Self::VsCode,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::GeminiCli => "Gemini CLI",
            Self::ClaudeDesktop => "Claude Desktop",
            Self::Cursor => "Cursor",
            Self::VsCode => "VS Code",
        }
    }

    /// How to add natizap, run as `executable mcp`, to this agent.
    pub(crate) fn setup(self, executable: &Path) -> Setup {
        let path = executable.to_string_lossy();
        let command = quoted(&path);
        let entry = json!({ "command": path, "args": ["mcp"] });
        let config = |key: &str| {
            serde_json::to_string_pretty(&json!({ key: { "natizap": entry } })).unwrap_or_default()
        };
        match self {
            Self::ClaudeCode => Setup {
                place: "Run in a terminal:",
                snippet: format!("claude mcp add --scope user natizap -- {command} mcp"),
            },
            Self::Codex => Setup {
                place: "Run in a terminal:",
                snippet: format!("codex mcp add natizap -- {command} mcp"),
            },
            Self::GeminiCli => Setup {
                place: "Run in a terminal:",
                snippet: format!("gemini mcp add --scope user natizap {command} mcp"),
            },
            Self::ClaudeDesktop => Setup {
                place: if cfg!(target_os = "windows") {
                    "Add to %APPDATA%\\Claude\\claude_desktop_config.json (Settings → Developer → Edit Config), then restart Claude:"
                } else if cfg!(target_os = "macos") {
                    "Add to ~/Library/Application Support/Claude/claude_desktop_config.json (Settings → Developer → Edit Config), then restart Claude:"
                } else {
                    "Add to claude_desktop_config.json (Settings → Developer → Edit Config), then restart Claude:"
                },
                snippet: config("mcpServers"),
            },
            Self::Cursor => Setup {
                place: "Add to ~/.cursor/mcp.json:",
                snippet: config("mcpServers"),
            },
            Self::VsCode => Setup {
                place: "Run “MCP: Open User Configuration” from the command palette and add:",
                snippet: serde_json::to_string_pretty(&json!({
                    "servers": { "natizap": { "type": "stdio", "command": path, "args": ["mcp"] } }
                }))
                .unwrap_or_default(),
            },
        }
    }
}

/// `path` as the system's shell reads it as one word.
fn quoted(path: &str) -> String {
    let plain = path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/\\:._-+".contains(c));
    if plain {
        path.to_owned()
    } else if cfg!(target_os = "windows") {
        format!("\"{path}\"")
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_name_the_executable_as_one_word() {
        let setup = Agent::ClaudeCode.setup(Path::new("/usr/bin/natizap"));
        assert_eq!(
            setup.snippet,
            "claude mcp add --scope user natizap -- /usr/bin/natizap mcp"
        );
        if cfg!(unix) {
            let spaced = Agent::Codex.setup(Path::new("/home/me/My Apps/natizap"));
            assert_eq!(
                spaced.snippet,
                "codex mcp add natizap -- '/home/me/My Apps/natizap' mcp"
            );
        }
    }

    #[test]
    fn configurations_are_json_naming_the_executable() -> Result<(), serde_json::Error> {
        let path = Path::new(r"C:\Users\me\AppData\Local\Programs\YAYAChats\YAYAChats.exe");
        for (agent, key) in [
            (Agent::ClaudeDesktop, "mcpServers"),
            (Agent::Cursor, "mcpServers"),
            (Agent::VsCode, "servers"),
        ] {
            let config: serde_json::Value = serde_json::from_str(&agent.setup(path).snippet)?;
            assert_eq!(
                config[key]["natizap"]["command"],
                path.to_string_lossy().as_ref()
            );
            assert_eq!(config[key]["natizap"]["args"][0], "mcp");
        }
        Ok(())
    }
}
