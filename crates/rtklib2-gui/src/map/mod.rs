//! The globe of the view Map: the projection, and the world map that lies in the
//! program.

pub(crate) mod projection;
#[allow(dead_code, reason = "for the tracks on the map")]
pub(crate) mod thin;
pub(crate) mod world;
#[cfg(test)]
mod world_build;
