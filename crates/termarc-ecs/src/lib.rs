//! A small, single-threaded sparse-set ECS.
//!
//! * [`Entity`] handles are generational: a despawned entity's handle never aliases a new one.
//! * Each component type is stored in its own [`SparseSet`] (O(1) insert/remove/lookup,
//!   dense iteration).
//! * Storages and resources are runtime borrow-checked (`RefCell`), so queries take `&World`
//!   and several can be alive at once as long as they don't conflict.
//! * Structural changes (spawn/despawn/insert/remove) need `&mut World`; inside a query loop use
//!   [`Commands`] and apply them with [`World::flush_commands`].
//!
//! ```
//! use termarc_ecs::*;
//! struct Pos(i32);
//! struct Vel(i32);
//!
//! let mut world = World::new();
//! world.spawn((Pos(0), Vel(2)));
//! world.spawn((Pos(10),));
//! for (pos, vel) in world.query::<(&mut Pos, &Vel)>().iter() {
//!     pos.0 += vel.0;
//! }
//! let total: i32 = world.query::<&Pos>().iter().map(|p| p.0).sum();
//! assert_eq!(total, 12);
//! ```

mod bundle;
mod commands;
mod entity;
mod events;
mod query;
mod sparse_set;
mod world;

pub use bundle::Bundle;
pub use commands::Commands;
pub use entity::Entity;
pub use events::{EventReader, Events};
pub use query::{Driver, QueryBorrow, QueryData, QueryFilter, QueryIter, With, Without};
pub use sparse_set::SparseSet;
pub use world::{Res, ResMut, World};

/// Marker for types that can be stored as components or resources. Implemented for every
/// `'static` type.
pub trait Component: 'static {}
impl<T: 'static> Component for T {}
