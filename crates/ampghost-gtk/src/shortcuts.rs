const COMMAND_MODIFIER: &str = if cfg!(target_os = "macos") {
    "<Meta>"
} else {
    "<Control>"
};

pub fn command(key: &str) -> String {
    format!("{COMMAND_MODIFIER}{key}")
}
