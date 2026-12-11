//! Built-in commands and the glue between the input box and
//! [`CommandController`].
//!
//! Ported from `controllers/commands/CommandController.cpp`. Each group of
//! built-ins lives in its own file, like `controllers/commands/builtin/**`
//! in C++; add a file and register its commands in [`register_builtins`].

mod misc;

use std::path::PathBuf;

use chatterino_core::commands::{CommandController, CommandEnv, CommandsFile};
use chatterino_core::layout::SplitId;

use super::ChatterinoApp;

/// What a built-in gets, like the C++ `CommandContext`.
pub struct CommandContext {
    /// The typed words, the command name first.
    pub words: Vec<String>,
    /// The channel the command was typed in.
    pub channel: String,
    /// The split whose input box it was typed in.
    pub split: SplitId,
}

/// A built-in command. Returns text to send as a chat message, usually
/// empty.
pub type Builtin = fn(&mut ChatterinoApp, &CommandContext) -> String;

pub type Commands = CommandController<Builtin>;

/// Registers the built-in commands, in the order of the C++ constructor
/// (that order is also the tab completion order).
pub fn register_builtins(commands: &mut Commands) {
    // Deprecated commands.
    commands.register("/follow", misc::follow);
    commands.register("/unfollow", misc::unfollow);

    // Supported commands.
    commands.register("/requests", misc::requests);
    commands.register("/lowtrust", misc::lowtrust);
    commands.register("/popout", misc::popout);
    commands.register("/clearmessages", misc::clearmessages);
    commands.register("/openurl", misc::open_url);
    commands.register("/raw", misc::send_raw_message);
    #[cfg(debug_assertions)]
    commands.register("/fakemsg", misc::inject_fake_message);
    commands.register("/copy", misc::copy_to_clipboard);
}

/// Builds the command controller with the built-ins and the user's custom
/// commands from `commands.json`.
pub fn load() -> Commands {
    let mut commands = Commands::default();
    register_builtins(&mut commands);
    if let Some(path) = commands_path()
        && let Ok(text) = std::fs::read_to_string(&path)
    {
        match serde_json::from_str::<CommandsFile>(&text) {
            Ok(file) => commands.set_custom_commands(file.commands),
            Err(err) => tracing::warn!("could not read {}: {err}", path.display()),
        }
    }
    commands
}

/// Where `commands.json` lives: `Settings/` in the app data folder, like
/// `Paths::settingsDirectory` (`%APPDATA%\Chatterino2-Rust\Settings` on
/// Windows). The file has the C++ format, so a `commands.json` copied from
/// Chatterino works as is.
///
/// TODO: switch to `chatterino_core::paths` once it lands.
fn settings_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CHATTERINO_SETTINGS_DIR") {
        return Some(dir.into());
    }
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Chatterino2-Rust"));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Application Support/chatterino-rust"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .map(|d| d.join("chatterino-rust"));
    base.map(|b| b.join("Settings"))
}

fn commands_path() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("commands.json"))
}

/// The commands tab completion offers: custom, then built-in, then
/// Twitch's (`CommandSource::initializeItems`).
pub fn completion_items(commands: &Commands) -> Vec<chatterino_core::completion::CommandItem> {
    chatterino_core::completion::command_items(
        commands.custom_commands().iter().map(|c| c.name.as_str()),
        commands.builtin_names().iter().map(String::as_str),
    )
}

impl ChatterinoApp {
    /// The values custom command `{variables}` refer to.
    pub(super) fn command_env(&self, channel_name: &str) -> CommandEnv {
        let channel = self.state.channel(channel_name);
        CommandEnv {
            channel_name: channel_name.to_owned(),
            channel_id: channel.and_then(|c| c.room_state.room_id.clone()),
            // Filled in once live status is tracked.
            stream_game: None,
            stream_title: None,
            my_id: self
                .account
                .as_ref()
                .map(|a| a.user_id.clone())
                .unwrap_or_default(),
            my_name: self
                .account
                .as_ref()
                .map(|a| a.login.clone())
                .unwrap_or_default(),
            message: None,
        }
    }

    /// Adds a system message to a channel (`Channel::addSystemMessage`).
    pub(super) fn add_system_message(&mut self, channel: &str, text: &str) {
        if let Some(channel) = self.state.channel_mut(channel) {
            channel.push(chatterino_core::Message::system(text));
        }
    }
}
