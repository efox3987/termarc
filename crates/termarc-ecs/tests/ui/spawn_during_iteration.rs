use termarc_ecs::World;
struct A;
fn main() {
    let mut w = World::new();
    w.spawn((A,));
    for _a in w.query::<&A>().iter() {
        w.spawn((A,)); // structural change needs &mut World: must use Commands
    }
}
