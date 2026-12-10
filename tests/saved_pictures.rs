//! The saved-picture check (`saved/mod.rs`) never passes without comparing
//! where verify runs: only `UPDATE_PICTURES=1` saves (a leftover
//! `UPDATE_PICTURES=0` compares), never with `LUMEL_EXPECT_GPU` set, and with
//! it set pictures saved on another adapter, or none saved, fail instead of
//! being skipped.

#[path = "saved/mod.rs"]
mod saved;

use saved::{compared, updating};

#[test]
fn only_update_pictures_1_saves_and_never_where_the_card_is_expected() {
    assert_eq!(updating(None, false), Ok(false));
    assert_eq!(updating(Some("1"), false), Ok(true));
    for other in ["0", "", "true", "yes", " 1"] {
        assert_eq!(updating(Some(other), false), Ok(false), "UPDATE_PICTURES={other:?}");
    }
    // verify sets LUMEL_EXPECT_GPU: a run that saves can't pass there.
    assert!(updating(Some("1"), true).is_err());
    assert_eq!(updating(Some("0"), true), Ok(false));
    assert_eq!(updating(None, true), Ok(false));
}

#[test]
fn where_the_card_is_expected_another_adapter_or_none_saved_fails() {
    let card = "NVIDIA GeForce RTX 3060 Ti";
    assert_eq!(compared(Some("NVIDIA GeForce RTX 3060 Ti\r\n"), card, true), Ok(true));
    // Elsewhere skipped (said on stderr): another card's pictures differ by a level here and there.
    assert_eq!(compared(Some("AMD Radeon RX 7600"), card, false), Ok(false));
    assert_eq!(compared(None, card, false), Ok(false));
    // Where the card is expected, nothing is skipped.
    assert!(compared(Some("AMD Radeon RX 7600"), card, true).is_err());
    assert!(compared(None, card, true).is_err());
}
