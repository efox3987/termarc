//! Grid-game toolkit: the algorithms most tile-based (and especially roguelike) games need.
//!
//! Everything works on plain closures over [`Point`](termarc_core::Point)s, so it is
//! independent of how a game stores its map; [`Grid`] is provided as a convenient container.

pub mod dijkstra;
pub mod energy;
pub mod fov;
mod grid;
pub mod line;
pub mod mapgen;
pub mod path;

pub use dijkstra::DijkstraMap;
pub use energy::EnergyScheduler;
pub use fov::fov;
pub use grid::Grid;
pub use line::line;
pub use path::astar;
