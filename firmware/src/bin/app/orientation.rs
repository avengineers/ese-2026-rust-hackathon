//! Orientation gesture: an up move followed by a down move (or down then up) asks the main
//! logic to turn the screen by 180 degrees.
//!
//! Why a pair and not a single move: after up and down the board is back at the same
//! height, so the gesture is clearly on purpose. A single move also happens when someone
//! just puts the board on a higher table.
//!
//! Why this task sends a request (`Flip`) and not the new orientation: the buttons can also
//! turn the screen, so only one place may own the orientation, and that is the main logic.

use defmt::info;
use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex,
    channel::{Receiver, Sender},
};
use embassy_time::{Duration, Instant};

// `crate::` is this program; `pressure::Move` is the type from pressure.rs.
use crate::pressure::Move;

// The second move must end within this time after the first one, else the first is forgotten.
// Without it, lifting the board now and putting it down an hour later would flip the screen.
const PAIR_WINDOW: Duration = Duration::from_secs(5);

/// Request to turn the screen by 180 degrees. A struct without fields: the message itself is
/// the information, like an event flag.
#[derive(Clone, Copy, defmt::Format)]
pub struct Flip;

/// Receives moves from the MOVES queue and sends a `Flip` into the FLIPS queue for each pair.
#[embassy_executor::task]
pub async fn task(
    moves: Receiver<'static, CriticalSectionRawMutex, Move, 4>,
    flips: Sender<'static, CriticalSectionRawMutex, Flip, 4>,
) {
    // The move that may start a pair, and when it ended. `(Move, Instant)` is a tuple: an
    // unnamed struct with two fields. None = no move is waiting for its partner.
    // Local variables of the task act as the task's state, like static variables in a C
    // task function.
    let mut first_move: Option<(Move, Instant)> = None;
    loop {
        // Sleeps until the sensor task puts a move into the MOVES queue.
        let new_move = moves.receive().await;
        let now = Instant::now();
        match first_move {
            // A waiting move in the other direction, recent enough: this is a pair.
            Some((direction, ended_at))
                if direction != new_move && now - ended_at <= PAIR_WINDOW =>
            {
                info!("gesture: flip");
                flips.send(Flip).await;
                // Both moves are used up; the next pair starts fresh.
                first_move = None;
            }
            // No waiting move, the same direction again, or too late: this move becomes the
            // new first move of a possible pair.
            _ => first_move = Some((new_move, now)),
        }
    }
}
