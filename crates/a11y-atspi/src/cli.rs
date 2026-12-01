//! The arguments the server appends to `accessibility_command`: `[--app NAME] --max-nodes N`.

use clap::{Parser, Subcommand};

#[derive(Parser, Debug, PartialEq, Eq)]
#[command(
    version,
    about = "Print the AT-SPI tree of an application as JSON, for the accessibility_command of a profile"
)]
pub struct Args {
    #[command(subcommand)]
    pub command: Option<Command>,
    /// The application or window whose name contains this (case-insensitive). Defaults to the application
    /// that has the active window.
    #[arg(long)]
    pub app: Option<String>,
    /// Stop after this many nodes and mark the tree truncated.
    #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u32).range(1..=2000))]
    pub max_nodes: u32,
}

#[derive(Subcommand, Debug, PartialEq, Eq)]
pub enum Command {
    /// Ask the GNOME Shell extension `window-locator` to allow this program to ask where windows are. It
    /// shows a dialog in the Shell; answer it there. Prints `allowed`, `denied` or `pending`.
    Allow {
        /// Also ask for the list of all windows with their titles (what `windows` needs): the dialog starts
        /// with that box ticked; the person decides. Without it, only the position of a window is asked for.
        #[arg(long)]
        list: bool,
    },
    /// Print the windows of the desktop as the JSON `window_list_command` expects (needs the extension, and
    /// that this program was allowed to list the windows: `allow --list`).
    Windows,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, clap::Error> {
        Args::try_parse_from(std::iter::once("a11y-atspi").chain(args.iter().copied()))
    }

    #[test]
    fn the_arguments_the_server_appends_are_accepted() {
        assert_eq!(
            parse(&[]).unwrap(),
            Args {
                command: None,
                app: None,
                max_nodes: 300
            }
        );
        assert_eq!(
            parse(&["--app", "Text Editor", "--max-nodes", "50"]).unwrap(),
            Args {
                command: None,
                app: Some("Text Editor".into()),
                max_nodes: 50
            }
        );
    }

    #[test]
    fn allow_is_a_command_of_its_own() {
        assert_eq!(
            parse(&["allow"]).unwrap().command,
            Some(Command::Allow { list: false })
        );
        assert_eq!(
            parse(&["allow", "--list"]).unwrap().command,
            Some(Command::Allow { list: true })
        );
        assert_eq!(parse(&["windows"]).unwrap().command, Some(Command::Windows));
        assert_eq!(parse(&[]).unwrap().command, None);
        assert!(parse(&["unknown-command"]).is_err());
    }

    #[test]
    fn the_node_limit_is_between_1_and_2000() {
        assert!(parse(&["--max-nodes", "0"]).is_err());
        assert!(parse(&["--max-nodes", "2001"]).is_err());
        assert!(parse(&["--max-nodes", "2000"]).is_ok());
        assert!(parse(&["--max-nodes", "many"]).is_err());
    }
}
