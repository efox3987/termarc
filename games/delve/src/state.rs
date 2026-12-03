//! Game states, player actions and key bindings.

use termarc::prelude::*;

/// Which screen is active. `Playing` stays at the bottom of the state stack while overlays
/// (inventory, targeting, help, death/victory) are pushed on top of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GameState {
    /// Title screen.
    MainMenu,
    /// The dungeon.
    Playing,
    /// Inventory overlay.
    Inventory(InvMode),
    /// Choosing a target cell for a scroll.
    Targeting,
    /// Key help overlay.
    Help,
    /// Game over overlay.
    Dead,
    /// Victory overlay.
    Victory,
}

/// What selecting an inventory item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InvMode {
    /// Use / equip.
    Use,
    /// Drop.
    Drop,
}

/// Commands the player can issue in the dungeon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    /// Step (or attack) in a direction.
    Move(Dir),
    /// Skip a turn.
    Wait,
    /// Pick up an item.
    PickUp,
    /// Open the inventory.
    Inventory,
    /// Open the drop menu.
    Drop,
    /// Take the stairs down.
    Descend,
    /// Show help.
    Help,
    /// Confirm (targeting).
    Confirm,
    /// Cancel / close.
    Cancel,
    /// Quit the program.
    Quit,
}

/// Default key bindings.
pub fn actions() -> ActionMap<Act> {
    ActionMap::new()
        .with_all(
            keys::directions()
                .into_iter()
                .map(|(k, d)| (k, Act::Move(d))),
        )
        .with('.', Act::Wait)
        .with('5', Act::Wait)
        .with('g', Act::PickUp)
        .with(',', Act::PickUp)
        .with('i', Act::Inventory)
        .with('d', Act::Drop)
        .with('>', Act::Descend)
        .with('?', Act::Help)
        .with(KeyCode::Enter, Act::Confirm)
        .with('f', Act::Confirm)
        .with(KeyCode::Esc, Act::Cancel)
        .with('Q', Act::Quit)
}
