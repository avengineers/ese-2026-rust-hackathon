//! Orientation: an up move followed by a down move (or down then up) flips the orientation.
//!
//! Why a pair and not a single move: after up and down the board is back at the same
//! height, so the gesture is clearly on purpose. A single move also happens when someone
//! just puts the board on a higher table.

use defmt::info;
use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex,
    channel::{Receiver, Sender},
};
use embassy_time::{Duration, Instant};

// `crate::` is this program; `pressure::Move` is the type from pressure.rs.
use crate::pressure::Move;

// The second move must end within this time after the first one, else the first is forgotten.
// Without it, lifting the board now and putting it down an hour later would flip the text.
const PAIR_WINDOW: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, defmt::Format)]
pub enum Orientation {
    Normal,
    UpsideDown,
}

/// Sends the new `Orientation` each time it changes.
#[embassy_executor::task]
pub async fn task(
    moves: Receiver<'static, CriticalSectionRawMutex, Move, 4>,
    orientations: Sender<'static, CriticalSectionRawMutex, Orientation, 4>,
) {
    // Local variables of the task loop act as the task's state, like static variables in a
    // C task function.
    let mut orientation = Orientation::Normal;
    // The move that may start a pair, and when it ended. `(Move, Instant)` is a tuple: an
    // unnamed struct with two fields. None = no move is waiting for its partner.
    let mut first_move: Option<(Move, Instant)> = None;
    loop {
        // Sleeps until the pressure task reports a move.
        let new_move = moves.receive().await;
        let now = Instant::now();
        match first_move {
            // A waiting move in the other direction, recent enough: this is a pair. Flip.
            Some((direction, ended_at))
                if direction != new_move && now - ended_at <= PAIR_WINDOW =>
            {
                orientation = match orientation {
                    Orientation::Normal => Orientation::UpsideDown,
                    Orientation::UpsideDown => Orientation::Normal,
                };
                info!("orientation {}", orientation);
                orientations.send(orientation).await;
                // Both moves are used up; the next pair starts fresh.
                first_move = None;
            }
            // No waiting move, the same direction again, or too late: this move becomes the
            // new first move of a possible pair.
            _ => first_move = Some((new_move, now)),
        }
    }
}
