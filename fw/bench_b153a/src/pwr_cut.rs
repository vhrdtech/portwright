//! The crash handlers' way to switch everything off, and no over-current cut: nothing is ever on.

pub fn force_off() {
    crate::board::power_off();
}

pub fn set_threshold(_ma: i32) {}
