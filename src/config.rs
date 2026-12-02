use std::{
    env,
    path::{Path, PathBuf},
};

use anyhow::Context;
use jiff::{fmt::strtime, ZonedDateTime};
use serde::Deserialize;
use smart_default::SmartDefault;
use umbra::optional;

use crate::color::{OptionalTheme, Theme};

const STU_ROOT_DIR_ENV_VAR: &str = "STU_ROOT_DIR";

const APP_BASE_DIR: &str = ".stu";
const CONFIG_FILE_NAME: &str = "config.toml";
const KEYBINDINGS_FILE_NAME: &str = "keybindings.toml";
const ERROR_LOG_FILE_NAME: &str = "error.log";
const DEBUG_LOG_FILE_NAME: &str = "debug.log";
const DOWNLOAD_DIR: &str = "download";
const PREVIEW_THEME_DIR: &str = "preview_theme";
const PREVIEW_SYNTAX_DIR: &str = "preview_syntax";

#[optional(derives = [Deserialize])]
#[derive(Debug, Clone, SmartDefault)]
pub struct Config {
    #[default(_code = "default_download_dir()")]
    pub download_dir: String,
    #[default = 5]
    pub max_concurrent_requests: usize,
    #[default = "us-east-1"]
    pub default_region: String,
    #[nested]
    pub ui: UiConfig,
    #[nested]
    pub preview: PreviewConfig,
}

#[optional(derives = [Deserialize])]
#[derive(Debug, Clone, SmartDefault)]
pub struct UiConfig {
    #[nested]
    pub header: UiHeaderConfig,
    #[nested]
    pub bucket_list: UiBucketListConfig,
    #[nested]
    pub object_list: UiObjectListConfig,
    #[nested]
    pub object_detail: UiObjectDetailConfig,
    #[nested]
    pub help: UiHelpConfig,
    #[nested]
    pub theme: Theme,
}

#[optional(derives = [Deserialize])]
#[derive(Debug, Clone, SmartDefault)]
pub struct UiHeaderConfig {
    #[default = true]
    pub show_region: bool,
}

#[optional(derives = [Deserialize])]
#[derive(Debug, Clone, SmartDefault)]
pub struct UiBucketListConfig {
    #[default(BucketListDefaultSort::Default)]
    pub default_sort: BucketListDefaultSort,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BucketListDefaultSort {
    Default,
    NameAsc,
    NameDesc,
}

#[optional(derives = [Deserialize])]
#[derive(Debug, Clone, SmartDefault)]
pub struct UiObjectListConfig {
    #[default = "%Y-%m-%d %H:%M:%S"]
    pub date_format: String,
    #[default = 19] // // "2021-01-01 12:34:56".len()
    pub date_width: usize,
    #[default(ObjectListDefaultSort::Default)]
    pub default_sort: ObjectListDefaultSort,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectListDefaultSort {
    Default,
    NameAsc,
    NameDesc,
    DateAsc,
    DateDesc,
    SizeAsc,
    SizeDesc,
}

#[optional(derives = [Deserialize])]
#[derive(Debug, Clone, SmartDefault)]
pub struct UiObjectDetailConfig {
    #[default = "%Y-%m-%d %H:%M:%S"]
    pub date_format: String,
}

#[optional(derives = [Deserialize])]
#[derive(Debug, Clone, SmartDefault)]
pub struct UiHelpConfig {
    #[default = 100]
    pub max_help_width: usize,
}

#[optional(derives = [Deserialize])]
#[derive(Debug, Clone, SmartDefault)]
pub struct PreviewConfig {
    #[default = false]
    pub highlight: bool,
    #[default = "base16-ocean.dark"]
    pub highlight_theme: String,
    #[default = false]
    pub image: bool,
    #[default(vec![
        "utf-8".into(),
        "utf-16be".into(),
        "utf-16le".into(),
    ])]
    pub encodings: Vec<String>,
    #[default = false]
    pub auto_detect_encoding: bool,
}

fn default_download_dir() -> String {
    match Config::get_app_base_dir() {
        Ok(dir) => {
            let path = dir.join(DOWNLOAD_DIR);
            String::from(path.to_string_lossy())
        }
        Err(_) => "".to_string(),
    }
}

impl Config {
    pub fn load() -> anyhow::Result<Config> {
        let dir = Config::get_app_base_dir()?;
        if !dir.exists() {
            std::fs::create_dir_all(&dir)?;
        }
        let path = dir.join(CONFIG_FILE_NAME);
        let config = if path.exists() {
            let content = std::fs::read_to_string(path)?;
            let mut config: OptionalConfig = toml::from_str(&content)?;
            if let Some(ref mut download_dir) = config.download_dir {
                *download_dir = Self::expand_env_vars(download_dir)?;
            }
            config.into()
        } else {
            Config::default()
        };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> anyhow::Result<()> {
        for (key, format) in [
            (
                "ui.object_list.date_format",
                &self.ui.object_list.date_format,
            ),
            (
                "ui.object_detail.date_format",
                &self.ui.object_detail.date_format,
            ),
        ] {
            strtime::format(format, &ZonedDateTime::UNIX_EPOCH)
                .with_context(|| format!("Invalid date format for {key}"))?;
        }
        Ok(())
    }

    fn expand_env_vars(path: &str) -> anyhow::Result<String> {
        let mut result = path.to_string();
        while let Some(start) = result.find('$') {
            let remaining = &result[start + 1..];
            let end = remaining
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(remaining.len());
            let var_name = &remaining[..end];
            let var_value = match var_name {
                STU_ROOT_DIR_ENV_VAR => Config::get_app_base_dir()?.to_string_lossy().to_string(),
                _ => env::var(var_name)
                    .map_err(|_| anyhow::anyhow!("Environment variable '{var_name}' not set"))?,
            };
            result.replace_range(start..start + 1 + end, &var_value);
        }

        Ok(result)
    }

    pub fn download_file_path<P: AsRef<Path>>(&self, name: P) -> PathBuf {
        let dir = PathBuf::from(self.download_dir.clone());
        dir.join(name)
    }

    pub fn keybindings_file_path() -> anyhow::Result<PathBuf> {
        let dir = Config::get_app_base_dir()?;
        Ok(dir.join(KEYBINDINGS_FILE_NAME))
    }

    pub fn error_log_path() -> anyhow::Result<PathBuf> {
        let dir = Config::get_app_base_dir()?;
        Ok(dir.join(ERROR_LOG_FILE_NAME))
    }

    pub fn debug_log_path() -> anyhow::Result<PathBuf> {
        let dir = Config::get_app_base_dir()?;
        Ok(dir.join(DEBUG_LOG_FILE_NAME))
    }

    pub fn preview_theme_dir_path() -> anyhow::Result<PathBuf> {
        let dir = Config::get_app_base_dir()?;
        Ok(dir.join(PREVIEW_THEME_DIR))
    }

    pub fn preview_syntax_dir_path() -> anyhow::Result<PathBuf> {
        let dir = Config::get_app_base_dir()?;
        Ok(dir.join(PREVIEW_SYNTAX_DIR))
    }

    fn get_app_base_dir() -> anyhow::Result<PathBuf> {
        match env::var(STU_ROOT_DIR_ENV_VAR) {
            Ok(dir) => Ok(PathBuf::from(dir)),
            Err(_) => {
                // default
                env::home_dir()
                    .map(|home| home.join(APP_BASE_DIR))
                    .context("Failed to load home directory")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;
    use rstest::rstest;

    use super::*;

    fn parse_config(input: &str) -> Config {
        let config: OptionalConfig = toml::from_str(input).unwrap();
        config.into()
    }

    #[test]
    fn default_config_is_valid() {
        Config::default().validate().unwrap();
    }

    #[rstest]
    #[case("%Y-%m-%d %H:%M:%S %:z")]
    #[case("%Q")]
    #[case("date %%")]
    fn accepts_date_formats(#[case] format: &str) {
        let mut config = Config::default();
        config.ui.object_list.date_format = format.into();
        config.ui.object_detail.date_format = format.into();

        config.validate().unwrap();
    }

    #[rstest]
    #[case("object_list", "%J")]
    #[case("object_detail", "%")]
    fn invalid_date_format_reports_the_config_key(#[case] section: &str, #[case] format: &str) {
        let config = parse_config(&format!(
            r#"
[ui.{section}]
date_format = "{format}"
"#
        ));

        let error = config.validate().unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Invalid date format for ui.{section}.date_format")
        );
    }

    #[test]
    fn theme_defaults_when_omitted() {
        let config = parse_config("");

        assert_eq!(config.ui.theme.bg, Color::Reset);
        assert_eq!(config.ui.theme.link, Color::Blue);
        assert_eq!(config.ui.theme.list_selected_bg, Color::Cyan);
        assert!(config.ui.theme.object_dir_bold);
    }

    #[test]
    fn theme_accepts_ratatui_color_formats() {
        let config = parse_config(
            r##"
[ui.theme]
bg = "reset"
list_selected_bg = "#FFD166"
list_selected_fg = "42"
status_error = "bright-white"
object_dir_bold = false
"##,
        );

        assert_eq!(config.ui.theme.bg, Color::Reset);
        assert_eq!(
            config.ui.theme.list_selected_bg,
            Color::Rgb(0xFF, 0xD1, 0x66)
        );
        assert_eq!(config.ui.theme.list_selected_fg, Color::Indexed(42));
        assert_eq!(config.ui.theme.status_error, Color::White);
        assert!(!config.ui.theme.object_dir_bold);
        assert_eq!(config.ui.theme.dialog_selected, Color::Cyan);
    }

    #[test]
    fn header_show_region_defaults_to_true_when_omitted() {
        let config = parse_config("");
        assert!(config.ui.header.show_region);
    }

    #[test]
    fn header_show_region_can_be_disabled() {
        let config = parse_config(
            r#"
[ui.header]
show_region = false
"#,
        );
        assert!(!config.ui.header.show_region);
    }

    #[test]
    fn invalid_theme_color_is_rejected() {
        let result = toml::from_str::<OptionalConfig>(
            r#"
[ui.theme]
list_selected_bg = "not-a-color"
"#,
        );

        assert!(result.is_err());
    }
}
