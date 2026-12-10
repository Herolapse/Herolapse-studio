pub mod core;
pub mod error;
pub mod ui;

pub const APP_NAME: &str = "herolapse-studio";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
}

pub fn app_info() -> AppInfo {
    AppInfo {
        name: APP_NAME,
        version: APP_VERSION,
    }
}
