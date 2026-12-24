//! The globe of the view Map: the projection, the pictures of map services, and
//! the world map that lies in the program.

#[cfg_attr(not(test), expect(dead_code, reason = "no view draws shapes"))]
pub(crate) mod fill;
pub(crate) mod ground;
pub(crate) mod labels;
pub(crate) mod moves;
#[cfg_attr(not(test), expect(dead_code, reason = "no view draws satellites"))]
pub(crate) mod orbits;
#[cfg_attr(not(test), expect(dead_code, reason = "no view draws shapes"))]
pub(crate) mod path;
pub(crate) mod pictures;
pub(crate) mod projection;
pub(crate) mod source;
pub(crate) mod thin;
pub(crate) mod tiles;
pub(crate) mod world;
#[cfg(test)]
mod world_build;
