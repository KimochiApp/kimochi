//! One list of controllers from two readers: gilrs, and one that reads some models straight from
//! their HID reports (gamepad_dualsense.rs on Windows, gamepad_switch.rs on macOS).
use super::pick_active;

/// Keep the positions Settings uses for the primary controller. Replace each of gilrs's copies
/// of a HID pad in place, at most once per HID pad. A pad only visible through HID goes at the end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Gilrs(usize),
    Hid(usize),
}

/// `gilrs`: vendor and product of each controller gilrs lists. `products`: the HID pads', all
/// from `vendor`.
pub fn sources(gilrs: impl Iterator<Item = (Option<u16>, Option<u16>)>, vendor: u16, products: &[u16]) -> Vec<Source> {
    let mut used = vec![false; products.len()];
    let mut slots = Vec::new();
    for (index, ids) in gilrs.enumerate() {
        let hid =
            products.iter().enumerate().position(|(i, &product)| !used[i] && ids == (Some(vendor), Some(product)));
        slots.push(if let Some(i) = hid {
            used[i] = true;
            Source::Hid(i)
        } else {
            Source::Gilrs(index)
        });
    }
    slots.extend((0..used.len()).filter(|&i| !used[i]).map(Source::Hid));
    slots
}

pub fn active_slot(slots: &[Source], preferred: Option<usize>, last: Option<Source>) -> Option<usize> {
    let index = last.and_then(|source| slots.iter().position(|s| *s == source));
    pick_active(preferred, slots.len(), index)
}
