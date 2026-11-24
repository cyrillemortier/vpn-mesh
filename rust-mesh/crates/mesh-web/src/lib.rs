//! Serveur HTTP intégré au démon rust-mesh (Contrats v5) :
//! - page de statut par nœud (`status`), servie sur l'IP mesh, réservée aux clients du mesh ;
//! - portail d'enrôlement de l'autorité (`portal`), derrière oauth2-proxy.

pub mod codes;
pub mod identity;
mod pages;
pub mod portal;
pub mod ratelimit;
pub mod status;
#[cfg(test)]
mod testutil;

pub use portal::{PortalConfig, PortalState, portal_router, run_portal, serve_portal};
pub use status::{serve_status, start_status, status_router};
