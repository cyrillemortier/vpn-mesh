use std::path::PathBuf;

use ipnet::Ipv4Net;

use crate::{ForwardingGuard, run_cmd};

pub fn state_dir() -> PathBuf {
    PathBuf::from("/Library/Application Support/rust-mesh")
}
pub fn interface_name() -> Option<String> {
    None // utunN attribué par le système
}
pub fn is_privileged() -> bool {
    // SAFETY: geteuid n'a pas de précondition.
    unsafe { libc::geteuid() == 0 }
}
pub fn add_route(ifname: &str, _idx: u32, net: Ipv4Net) -> bool {
    run_cmd("route", &["-n", "add", "-net", &net.to_string(), "-interface", ifname])
}
pub fn del_route(_ifname: &str, _idx: u32, net: Ipv4Net) -> bool {
    run_cmd("route", &["-n", "delete", "-net", &net.to_string()])
}
pub fn enable_subnet_router(_: &str, _: Ipv4Net, _: &[Ipv4Net], _: bool) -> anyhow::Result<ForwardingGuard> {
    tracing::warn!("subnet router non supporté sur macOS");
    Ok(ForwardingGuard { _private: () })
}
pub fn drop_guard(_: &mut ForwardingGuard) {}
