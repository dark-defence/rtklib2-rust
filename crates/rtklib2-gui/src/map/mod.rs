//! The globe of the view Map: the projection, and the world map that lies in the
//! program.

#[expect(
    dead_code,
    reason = "the view does not draw the pictures of the ground"
)]
pub(crate) mod ground;
#[cfg_attr(not(test), expect(dead_code, reason = "no view shows map tiles"))]
pub(crate) mod pictures;
pub(crate) mod projection;
#[cfg_attr(not(test), expect(dead_code, reason = "no view shows map tiles"))]
pub(crate) mod source;
pub(crate) mod thin;
#[cfg_attr(not(test), expect(dead_code, reason = "no view shows map tiles"))]
pub(crate) mod tiles;
pub(crate) mod world;
#[cfg(test)]
mod world_build;
