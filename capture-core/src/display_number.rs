//! The number a Mac display is shown under ("Display 2").
//!
//! CoreGraphics display ids name a connection, not a position: an iPad used as a second
//! display gets a new, higher id each time it connects (#439). The number people see is the
//! display's place among those connected now.

/// A connected display, as CoreGraphics describes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Connected {
    pub id: u32,
    pub built_in: bool,
}

/// The place of display `id` among the connected ones, from 1: the built-in display first,
/// then the others by id, so the oldest connection comes first. The order the system lists
/// them in does not matter, nor does which one is the main display.
///
/// A display that has just gone, and so is not in `connected`, gets the next number.
pub(crate) fn display_number(id: u32, connected: &[Connected]) -> usize {
    let mut order = connected.to_vec();
    order.sort_by_key(|d| (!d.built_in, d.id));
    order.iter().position(|d| d.id == id).unwrap_or(order.len()) + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILT_IN: Connected = Connected { id: 1, built_in: true };

    fn external(id: u32) -> Connected {
        Connected { id, built_in: false }
    }

    #[test]
    fn a_reconnected_display_keeps_its_number() {
        // Recorded in #439: one iPad beside a MacBook, before and after reconnecting.
        for id in [12, 13] {
            assert_eq!(display_number(1, &[BUILT_IN, external(id)]), 1);
            assert_eq!(display_number(id, &[BUILT_IN, external(id)]), 2);
        }
    }

    #[test]
    fn the_listing_order_does_not_change_the_numbers() {
        // The main display is listed first, whichever one that is.
        for connected in [[BUILT_IN, external(3), external(7)], [external(7), BUILT_IN, external(3)]] {
            assert_eq!([1, 3, 7].map(|id| display_number(id, &connected)), [1, 2, 3]);
        }
    }

    #[test]
    fn the_built_in_display_is_first_whatever_its_id() {
        let built_in = Connected { id: 69_734_208, built_in: true };
        assert_eq!(display_number(built_in.id, &[external(5), built_in]), 1);
        assert_eq!(display_number(5, &[external(5), built_in]), 2);
    }

    #[test]
    fn displays_without_a_built_in_one_start_at_1() {
        assert_eq!(display_number(4, &[external(9), external(4)]), 1);
        assert_eq!(display_number(9, &[external(9), external(4)]), 2);
    }

    #[test]
    fn a_display_that_just_went_never_shares_a_number() {
        assert_eq!(display_number(12, &[BUILT_IN]), 2);
        assert_eq!(display_number(12, &[]), 1);
    }
}
