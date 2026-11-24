use std::path::PathBuf;

use ipnet::Ipv4Net;

use crate::{ForwardingGuard, run_cmd};

pub fn state_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    base.join("rust-mesh")
}
pub fn interface_name() -> Option<String> {
    Some("rust-mesh".into())
}
/// Best effort : `net session` n'aboutit qu'avec des droits administrateur.
pub fn is_privileged() -> bool {
    std::process::Command::new("net")
        .arg("session")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}
pub fn add_route(_ifname: &str, idx: u32, net: Ipv4Net) -> bool {
    run_cmd("netsh", &["interface", "ipv4", "add", "route", &format!("prefix={net}"), &format!("interface={idx}"), "store=active"])
}
pub fn del_route(_ifname: &str, idx: u32, net: Ipv4Net) -> bool {
    run_cmd("netsh", &["interface", "ipv4", "delete", "route", &format!("prefix={net}"), &format!("interface={idx}"), "store=active"])
}
pub fn enable_subnet_router(_: &str, _: Ipv4Net, _: &[Ipv4Net], _: bool) -> anyhow::Result<ForwardingGuard> {
    tracing::warn!("subnet router non supporté sur Windows");
    Ok(ForwardingGuard { _private: () })
}
pub fn drop_guard(_: &mut ForwardingGuard) {}
