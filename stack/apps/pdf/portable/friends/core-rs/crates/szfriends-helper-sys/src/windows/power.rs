//! What feeds this computer.

use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

const NO_BATTERY: u8 = 128;
const UNKNOWN: u8 = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Power {
    /// On mains. `None`: Windows doesn't know.
    pub mains: Option<bool>,
    /// The charge of its battery in percent. `None`: it has none, or Windows doesn't know.
    pub battery: Option<u8>,
    /// Windows' battery saver is on.
    pub saver: bool,
}

pub fn power() -> Option<Power> {
    // SAFETY: the structure holds only integers, for which zero is a value.
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: Windows fills the structure, which outlives the call.
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return None;
    }
    let none = status.BatteryFlag != UNKNOWN && status.BatteryFlag & NO_BATTERY != 0;
    Some(Power {
        mains: match status.ACLineStatus {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        battery: (!none && status.BatteryLifePercent <= 100).then_some(status.BatteryLifePercent),
        saver: status.SystemStatusFlag == 1,
    })
}
