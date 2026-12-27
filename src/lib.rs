#[cfg(target_os = "android")]
mod android;
pub mod download;
pub mod http;
pub mod links;
pub mod mobile;
#[cfg(windows)]
pub mod proxy;
pub mod speedtest;
pub mod store;
#[cfg(windows)]
pub mod sysproxy;
