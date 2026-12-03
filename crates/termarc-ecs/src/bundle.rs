use crate::{Component, Entity, World};

/// A set of components inserted together: `()`, or tuples of up to 12 components.
///
/// ```
/// # use termarc_ecs::World;
/// let mut w = World::new();
/// let e = w.spawn((1u8, "name", 3.5f32));
/// assert!(w.has::<&str>(e));
/// ```
pub trait Bundle: 'static {
    /// Insert each component into `world` for `e` (which must be alive).
    fn insert_into(self, world: &mut World, e: Entity);
}

impl Bundle for () {
    fn insert_into(self, _: &mut World, _: Entity) {}
}

macro_rules! tuple_bundle {
    ($($name:ident),+) => {
        #[allow(non_snake_case)]
        impl<$($name: Component),+> Bundle for ($($name,)+) {
            fn insert_into(self, world: &mut World, e: Entity) {
                let ($($name,)+) = self;
                $(world.insert_one(e, $name);)+
            }
        }
    };
}

tuple_bundle!(A);
tuple_bundle!(A, B);
tuple_bundle!(A, B, C);
tuple_bundle!(A, B, C, D);
tuple_bundle!(A, B, C, D, E);
tuple_bundle!(A, B, C, D, E, F);
tuple_bundle!(A, B, C, D, E, F, G);
tuple_bundle!(A, B, C, D, E, F, G, H);
tuple_bundle!(A, B, C, D, E, F, G, H, I);
tuple_bundle!(A, B, C, D, E, F, G, H, I, J);
tuple_bundle!(A, B, C, D, E, F, G, H, I, J, K);
tuple_bundle!(A, B, C, D, E, F, G, H, I, J, K, L);
