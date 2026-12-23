//! What a controller has and how that is laid out for pages: the "standard" layout where the
//! kernel says that it is a gamepad (Documentation/input/gamepad.rst), else its buttons and
//! axes in the kernel's order, as in Firefox.

use std::collections::HashMap;

// (linux/input-event-codes.h)
const BTN_MISC: u16 = 0x100;
const BTN_MOUSE: u16 = 0x110;
const BTN_JOYSTICK: u16 = 0x120;
const BTN_GAMEPAD: u16 = 0x130;
const BTN_SOUTH: u16 = 0x130;
const BTN_EAST: u16 = 0x131;
const BTN_NORTH: u16 = 0x133;
const BTN_WEST: u16 = 0x134;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_TL2: u16 = 0x138;
const BTN_TR2: u16 = 0x139;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_MODE: u16 = 0x13c;
const BTN_THUMBL: u16 = 0x13d;
const BTN_THUMBR: u16 = 0x13e;
const BTN_DIGI: u16 = 0x140;
const BTN_WHEEL: u16 = 0x150;
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_DOWN: u16 = 0x221;
const BTN_DPAD_LEFT: u16 = 0x222;
const BTN_DPAD_RIGHT: u16 = 0x223;
const BTN_TRIGGER_HAPPY: u16 = 0x2c0;
const BTN_TRIGGER_HAPPY_END: u16 = 0x2e8;

const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
const ABS_RX: u16 = 0x03;
const ABS_RY: u16 = 0x04;
const ABS_RZ: u16 = 0x05;
const ABS_GAS: u16 = 0x09;
const ABS_BRAKE: u16 = 0x0a;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;
const ABS_HAT2X: u16 = 0x14;
const ABS_HAT2Y: u16 = 0x15;
/// (What comes after is no axis of a controller: pressure, tilt, volume, touches.)
const ABS_END: u16 = 0x18;

const INPUT_PROP_ACCELEROMETER: u16 = 6;

const SONY: u16 = 0x054c;
const NINTENDO: u16 = 0x057e;

/// A set of numbers as sysfs writes it: hexadecimal words, the highest first.
#[derive(Clone, Debug, Default)]
pub(crate) struct Bits(Vec<u64>);

impl Bits {
    pub(crate) fn from_sysfs(text: &str) -> Self {
        let mut words: Vec<u64> = text.split_whitespace().map(|word| u64::from_str_radix(word, 16).unwrap_or(0)).collect();
        words.reverse();
        Self(words)
    }

    pub(crate) fn has(&self, bit: u16) -> bool {
        self.0.get(usize::from(bit / 64)).is_some_and(|word| word >> (bit % 64) & 1 == 1)
    }

    fn within(&self, range: std::ops::Range<u16>) -> impl Iterator<Item = u16> + '_ {
        range.filter(|bit| self.has(*bit))
    }
}

/// What the kernel says of an input device.
#[derive(Clone, Debug, Default)]
pub(crate) struct Description {
    pub name: String,
    pub vendor: u16,
    pub product: u16,
    pub keys: Bits,
    pub axes: Bits,
    pub properties: Bits,
}

impl Description {
    /// Whether it is a controller: sticks and buttons of one, and not the touchpad or the
    /// motion sensors of a controller, which are devices of their own, or a tablet.
    pub(crate) fn is_controller(&self) -> bool {
        self.axes.has(ABS_X)
            && self.axes.has(ABS_Y)
            && self.keys.within(BTN_JOYSTICK..BTN_DIGI).next().is_some()
            && self.keys.within(BTN_DIGI..BTN_WHEEL).next().is_none()
            && !self.properties.has(INPUT_PROP_ACCELEROMETER)
    }

    /// As Firefox names it to pages.
    pub(crate) fn id(&self) -> String {
        format!("{:04x}-{:04x}-{}", self.vendor, self.product, self.name)
    }
}

/// Where the value of a button or an axis comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum From {
    Nothing,
    Key(u16),
    /// All the way of an axis: a stick (-1 to 1) or a trigger (0 to 1).
    Axis(u16),
    /// The half of a hat below its middle, and the one above it.
    Below(u16),
    Above(u16),
    /// A trigger that says how far it is pulled, of which some only say it by the key.
    Trigger(u16, u16),
}

#[derive(Clone, Debug)]
pub(crate) struct Layout {
    pub standard: bool,
    buttons: Vec<From>,
    axes: Vec<From>,
}

/// How far an axis goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Range {
    pub min: i32,
    pub max: i32,
}

/// Where the keys and axes of a device are.
#[derive(Clone, Debug, Default)]
pub(crate) struct Raw {
    pub keys: std::collections::HashSet<u16>,
    pub axes: HashMap<u16, i32>,
    pub ranges: HashMap<u16, Range>,
}

impl Raw {
    /// From 0 to 1.
    fn part(&self, axis: u16) -> f64 {
        let (Some(value), Some(range)) = (self.axes.get(&axis), self.ranges.get(&axis)) else {
            return 0.0;
        };
        let length = f64::from(range.max) - f64::from(range.min);
        if length <= 0.0 {
            return 0.0;
        }
        ((f64::from(*value) - f64::from(range.min)) / length).clamp(0.0, 1.0)
    }

    fn button(&self, from: From) -> f64 {
        let key = |key| if self.keys.contains(&key) { 1.0 } else { 0.0 };
        match from {
            From::Nothing => 0.0,
            From::Key(code) => key(code),
            From::Axis(axis) => self.part(axis),
            // (A hat is at -1, 0 or 1; one that is a stick counts from halfway.)
            From::Below(axis) => f64::from(u8::from(self.ranges.contains_key(&axis) && self.part(axis) < 0.25)),
            From::Above(axis) => f64::from(u8::from(self.part(axis) > 0.75)),
            From::Trigger(axis, code) => self.part(axis).max(key(code) * f64::from(u8::from(self.part(axis) == 0.0))),
        }
    }

    fn axis(&self, from: From) -> f64 {
        match from {
            From::Axis(axis) if self.ranges.contains_key(&axis) => self.part(axis) * 2.0 - 1.0,
            _ => 0.0,
        }
    }
}

impl Layout {
    pub(crate) fn of(device: &Description) -> Self {
        if device.keys.has(BTN_GAMEPAD) {
            Self::standard(device)
        } else {
            Self::as_it_comes(device)
        }
    }

    /// <https://w3c.github.io/gamepad/#dfn-standard-gamepad>
    fn standard(device: &Description) -> Self {
        let key = |code| if device.keys.has(code) { From::Key(code) } else { From::Nothing };
        let has = |axis| device.axes.has(axis);
        // The kernel names the upper and the left button by where they are, but drivers for
        // Xbox controllers (and the many made like them) go by the letters on them: their
        // X, on the left, says "north".
        let by_place = matches!(device.vendor, SONY | NINTENDO);
        let (left, upper) = if by_place { (BTN_WEST, BTN_NORTH) } else { (BTN_NORTH, BTN_WEST) };
        // The right stick is RX and RY, or, with the triggers called brake and gas (Xbox
        // controllers by Bluetooth), Z and RZ.
        let pedals = has(ABS_GAS) || has(ABS_BRAKE);
        let (right_x, right_y, left_trigger, right_trigger) = if has(ABS_RX) && has(ABS_RY) {
            if pedals {
                (ABS_RX, ABS_RY, ABS_BRAKE, ABS_GAS)
            } else if has(ABS_HAT2X) && has(ABS_HAT2Y) {
                (ABS_RX, ABS_RY, ABS_HAT2Y, ABS_HAT2X)
            } else {
                (ABS_RX, ABS_RY, ABS_Z, ABS_RZ)
            }
        } else {
            (ABS_Z, ABS_RZ, ABS_BRAKE, ABS_GAS)
        };
        let trigger = |axis, code| match (has(axis), device.keys.has(code)) {
            (true, true) => From::Trigger(axis, code),
            (true, false) => From::Axis(axis),
            (false, _) => key(code),
        };
        let cross = |code, hat, half: fn(u16) -> From| match device.keys.has(code) {
            true => From::Key(code),
            false if has(hat) => half(hat),
            false => From::Nothing,
        };
        let stick = |axis| if has(axis) { From::Axis(axis) } else { From::Nothing };
        Self {
            standard: true,
            buttons: vec![
                key(BTN_SOUTH),
                key(BTN_EAST),
                key(left),
                key(upper),
                key(BTN_TL),
                key(BTN_TR),
                trigger(left_trigger, BTN_TL2),
                trigger(right_trigger, BTN_TR2),
                key(BTN_SELECT),
                key(BTN_START),
                key(BTN_THUMBL),
                key(BTN_THUMBR),
                cross(BTN_DPAD_UP, ABS_HAT0Y, From::Below),
                cross(BTN_DPAD_DOWN, ABS_HAT0Y, From::Above),
                cross(BTN_DPAD_LEFT, ABS_HAT0X, From::Below),
                cross(BTN_DPAD_RIGHT, ABS_HAT0X, From::Above),
                key(BTN_MODE),
            ],
            axes: vec![stick(ABS_X), stick(ABS_Y), stick(right_x), stick(right_y)],
        }
    }

    /// The buttons and axes one after the other: joysticks, wheels, pedals.
    fn as_it_comes(device: &Description) -> Self {
        let keys = [
            BTN_JOYSTICK..BTN_DIGI,
            BTN_WHEEL..BTN_WHEEL + 0x10,
            BTN_DPAD_UP..BTN_DPAD_RIGHT + 1,
            BTN_TRIGGER_HAPPY..BTN_TRIGGER_HAPPY_END,
            BTN_MISC..BTN_MOUSE,
        ];
        Self {
            standard: false,
            buttons: keys.into_iter().flat_map(|range| device.keys.within(range).collect::<Vec<_>>()).map(From::Key).collect(),
            axes: device.axes.within(0..ABS_END).map(From::Axis).collect(),
        }
    }

    pub(crate) fn buttons(&self, raw: &Raw) -> Vec<f64> {
        self.buttons.iter().map(|from| raw.button(*from)).collect()
    }

    pub(crate) fn axes(&self, raw: &Raw) -> Vec<f64> {
        self.axes.iter().map(|from| raw.axis(*from)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(of: &[u16]) -> Bits {
        let mut words = vec![0u64; 12];
        for bit in of {
            words[usize::from(bit / 64)] |= 1 << (bit % 64);
        }
        words.reverse();
        Bits::from_sysfs(&words.iter().map(|word| format!("{word:x}")).collect::<Vec<_>>().join(" "))
    }

    const XPAD_KEYS: [u16; 11] = [BTN_SOUTH, BTN_EAST, BTN_NORTH, BTN_WEST, BTN_TL, BTN_TR, BTN_SELECT, BTN_START, BTN_MODE, BTN_THUMBL, BTN_THUMBR];

    fn xbox() -> Description {
        Description {
            name: "Microsoft X-Box 360 pad".into(),
            vendor: 0x045e,
            product: 0x028e,
            keys: bits(&XPAD_KEYS),
            axes: bits(&[ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ, ABS_HAT0X, ABS_HAT0Y]),
            properties: Bits::default(),
        }
    }

    fn raw(axes: &[(u16, i32, i32, i32)], keys: &[u16]) -> Raw {
        Raw {
            keys: keys.iter().copied().collect(),
            axes: axes.iter().map(|a| (a.0, a.1)).collect(),
            ranges: axes.iter().map(|a| (a.0, Range { min: a.2, max: a.3 })).collect(),
        }
    }

    fn pressed(layout: &Layout, raw: &Raw) -> Vec<usize> {
        layout.buttons(raw).iter().enumerate().filter(|(_, value)| **value > 0.1).map(|(at, _)| at).collect()
    }

    #[test]
    fn sysfs_words_are_read_from_the_end() {
        // (An Xbox 360 controller's own file.)
        let keys = Bits::from_sysfs("7cdb000000000000 0 0 0 0\n");
        assert_eq!(keys.within(0..0x300).collect::<Vec<_>>(), {
            let mut all = XPAD_KEYS.to_vec();
            all.sort();
            all
        });
        assert!(!Bits::from_sysfs("").has(3));
    }

    #[test]
    fn controllers_and_what_is_none() {
        assert!(xbox().is_controller());
        assert_eq!(xbox().id(), "045e-028e-Microsoft X-Box 360 pad");
        // The touchpad and the motion sensors of a DualSense, a keyboard, a mouse, a tablet.
        let sticks = bits(&[ABS_X, ABS_Y]);
        let none = [
            Description { keys: bits(&[BTN_MOUSE, 0x145, 0x14a]), axes: sticks.clone(), ..Default::default() },
            Description { axes: bits(&[ABS_X, ABS_Y, ABS_Z]), properties: bits(&[INPUT_PROP_ACCELEROMETER]), ..Default::default() },
            Description { keys: bits(&[1, 2, 30, 57]), ..Default::default() },
            Description { keys: bits(&[BTN_MOUSE, BTN_MOUSE + 1]), ..Default::default() },
            Description { keys: bits(&[BTN_DIGI, BTN_MISC]), axes: sticks, ..Default::default() },
        ];
        assert!(none.iter().all(|device| !device.is_controller()));
    }

    #[test]
    fn the_standard_layout_of_an_xbox_controller() {
        let layout = Layout::of(&xbox());
        assert!(layout.standard);
        let rest = [(ABS_X, 0, -32768, 32767), (ABS_Z, 0, 0, 255), (ABS_RZ, 0, 0, 255), (ABS_HAT0X, 0, -1, 1), (ABS_HAT0Y, 0, -1, 1)];
        assert_eq!(pressed(&layout, &raw(&rest, &[])), [] as [usize; 0]);
        for (key, at) in [(BTN_SOUTH, 0), (BTN_EAST, 1), (BTN_NORTH, 2), (BTN_WEST, 3), (BTN_TL, 4), (BTN_START, 9), (BTN_THUMBR, 11), (BTN_MODE, 16)] {
            assert_eq!(pressed(&layout, &raw(&rest, &[key])), [at]);
        }
        let mut moved = rest;
        moved[0].1 = 32767;
        moved[2].1 = 51;
        moved[3].1 = -1;
        moved[4].1 = 1;
        let state = raw(&moved, &[]);
        assert_eq!(pressed(&layout, &state), [7, 13, 14]);
        assert_eq!(layout.buttons(&state)[7], 0.2);
        assert_eq!(layout.axes(&state), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(layout.buttons(&state).len(), 17);
    }

    #[test]
    fn a_playstation_controller_goes_by_place() {
        let mut device = xbox();
        device.vendor = SONY;
        device.keys = bits(&[&XPAD_KEYS[..], &[BTN_TL2, BTN_TR2]].concat());
        let layout = Layout::of(&device);
        assert_eq!(pressed(&layout, &raw(&[], &[BTN_WEST])), [2]);
        assert_eq!(pressed(&layout, &raw(&[], &[BTN_NORTH])), [3]);
        // Its triggers say how far, and by a key that they are pulled at all.
        assert_eq!(layout.buttons(&raw(&[(ABS_Z, 127, 0, 254)], &[BTN_TL2]))[6], 0.5);
        assert_eq!(layout.buttons(&raw(&[], &[BTN_TR2]))[7], 1.0);
    }

    #[test]
    fn an_xbox_controller_by_bluetooth() {
        let mut device = xbox();
        device.axes = bits(&[ABS_X, ABS_Y, ABS_Z, ABS_RZ, ABS_GAS, ABS_BRAKE, ABS_HAT0X, ABS_HAT0Y]);
        let layout = Layout::of(&device);
        let state = raw(&[(ABS_Z, 65535, 0, 65535), (ABS_RZ, 0, 0, 65535), (ABS_GAS, 1023, 0, 1023), (ABS_BRAKE, 0, 0, 1023)], &[]);
        assert_eq!(layout.axes(&state), [0.0, 0.0, 1.0, -1.0]);
        assert_eq!(pressed(&layout, &state), [7]);
    }

    #[test]
    fn a_joystick_as_it_comes() {
        let device = Description {
            keys: bits(&[BTN_JOYSTICK, BTN_JOYSTICK + 1, BTN_JOYSTICK + 5, BTN_TRIGGER_HAPPY]),
            axes: bits(&[ABS_X, ABS_Y, 6, ABS_HAT0X, 0x28]),
            ..Default::default()
        };
        assert!(device.is_controller());
        let layout = Layout::of(&device);
        assert!(!layout.standard);
        let state = raw(&[(6, 0, 0, 255)], &[BTN_JOYSTICK + 5]);
        assert_eq!(layout.buttons(&state), [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(layout.axes(&state), [0.0, 0.0, -1.0, 0.0]);
    }

    #[test]
    fn a_range_of_nothing_is_no_number_of_its_own() {
        let layout = Layout::of(&xbox());
        let state = raw(&[(ABS_X, 5, 5, 5), (ABS_Z, 9, 0, 0), (ABS_Y, i32::MAX, i32::MIN, i32::MAX)], &[]);
        assert!(layout.axes(&state).iter().chain(&layout.buttons(&state)).all(|value| value.is_finite()));
        assert_eq!(layout.axes(&state)[1], 1.0);
    }
}
