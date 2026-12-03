use termarc_ecs::World;
struct A(i32);
fn main() {
    let mut w = World::new();
    w.spawn((A(1),));
    let items: Vec<&A> = w.query::<&A>().iter().collect(); // borrow of a dropped temporary
    println!("{}", items[0].0);
}
