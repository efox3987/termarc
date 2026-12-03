use termarc_ecs::{Res, World};
fn get() -> Res<'static, u32> {
    let mut w = World::new();
    w.insert_resource(1u32);
    w.resource::<u32>()
}
fn main() { get(); }
