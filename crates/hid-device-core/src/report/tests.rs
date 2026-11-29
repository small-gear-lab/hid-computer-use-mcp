use super::*;

/// One item of a HID report descriptor (short items only, which is all these use).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Item {
    /// 0 = main, 1 = global, 2 = local
    kind: u8,
    tag: u8,
    value: i32,
}

fn items(descriptor: &[u8]) -> Vec<Item> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < descriptor.len() {
        let prefix = descriptor[i];
        assert_ne!(prefix, 0xFE, "long items are not used");
        let size = match prefix & 0b11 {
            3 => 4,
            n => n as usize,
        };
        let data = &descriptor[i + 1..i + 1 + size];
        let mut value = 0i32;
        for (k, b) in data.iter().enumerate() {
            value |= (*b as i32) << (8 * k);
        }
        // sign-extend what is a signed quantity (Logical Minimum / Maximum)
        let (kind, tag) = ((prefix >> 2) & 0b11, prefix >> 4);
        if kind == 1 && (tag == 1 || tag == 2) && size > 0 {
            let bits = 8 * size as u32;
            value = (value << (32 - bits)) >> (32 - bits);
        }
        out.push(Item { kind, tag, value });
        i += 1 + size;
    }
    assert_eq!(i, descriptor.len(), "the last item runs past the end");
    out
}

/// What a walk through the descriptor found.
#[derive(Default, Debug)]
struct Summary {
    input_bits: u32,
    output_bits: u32,
    depth: i32,
    max_depth: i32,
    /// (usage page, usage min or usage, logical min, logical max, bits) for each input field
    fields: Vec<(u32, i32, i32, u32)>,
}

fn walk(descriptor: &[u8]) -> Summary {
    let mut s = Summary::default();
    let (mut size, mut count, mut lmin, mut lmax) = (0u32, 0u32, 0i32, 0i32);
    for item in items(descriptor) {
        match (item.kind, item.tag) {
            (1, 7) => size = item.value as u32,  // Report Size
            (1, 9) => count = item.value as u32, // Report Count
            (1, 1) => lmin = item.value,         // Logical Minimum
            (1, 2) => lmax = item.value,         // Logical Maximum
            (0, 10) => {
                s.depth += 1; // Collection
                s.max_depth = s.max_depth.max(s.depth);
            }
            (0, 12) => s.depth -= 1, // End Collection
            (0, 8) => {
                // Input: bit 0 set means constant, which still takes space in the report
                s.input_bits += size * count;
                s.fields.push((size * count, lmin, lmax, item.value as u32));
            }
            (0, 9) => s.output_bits += size * count, // Output
            _ => {}
        }
        assert!(s.depth >= 0, "End Collection without a Collection");
    }
    s
}

#[test]
fn the_descriptors_parse_cleanly_and_their_collections_balance() {
    for (name, d) in [
        ("keyboard", KEYBOARD_DESCRIPTOR),
        ("mouse", MOUSE_DESCRIPTOR),
        ("relative mouse", REL_MOUSE_DESCRIPTOR),
        ("pointer", &POINTER_DESCRIPTOR),
    ] {
        let s = walk(d);
        assert_eq!(s.depth, 0, "{name}: unbalanced collections");
        assert!(s.max_depth >= 1, "{name}");
        // a descriptor that starts with a Usage Page and ends by closing everything
        assert_eq!(d[0], 0x05, "{name}");
        assert_eq!(*d.last().unwrap(), 0xC0, "{name}");
    }
}

#[test]
fn the_keyboard_input_report_is_exactly_eight_bytes() {
    let s = walk(KEYBOARD_DESCRIPTOR);
    assert_eq!(s.input_bits, 8 * KEYBOARD_REPORT_LEN as u32);
    // modifiers (8), reserved (8), six key slots (48)
    assert_eq!(
        s.fields.iter().map(|f| f.0).collect::<Vec<_>>(),
        vec![8, 8, 48]
    );
    // the LED output report fills a whole byte
    assert_eq!(s.output_bits, 8);
}

#[test]
fn the_keyboard_declares_every_usage_the_host_can_send() {
    let s = walk(KEYBOARD_DESCRIPTOR);
    let keys = s.fields.last().unwrap();
    assert!(
        keys.2 >= KEYBOARD_MAX_USAGE as i32,
        "logical maximum {} is too low",
        keys.2
    );
    // every key the host library can name maps to a usage the descriptor covers
    let highest = [
        "f24",
        "menu",
        "pagedown",
        "numlock",
        "printscreen",
        "delete",
        "enter",
        // the Japanese keyboard's keys: a host ignores a usage the descriptor does not declare
        "zenkakuhankaku",
        "henkan",
        "muhenkan",
        "katakanahiragana",
    ]
    .iter()
    .map(|k| {
        hid_serial::usage::combo_tap(hid_serial::Layout::Us, &k.parse().unwrap())
            .unwrap()
            .1
    })
    .max()
    .unwrap();
    assert!(
        highest <= KEYBOARD_MAX_USAGE,
        "usage {highest:#x} is above the declared maximum {KEYBOARD_MAX_USAGE:#x}"
    );
    assert_eq!(
        highest, 0x8B,
        "Muhenkan is the highest usage the host sends"
    );
    // and the logical maximum is the two-byte form (a one-byte 0x91 would read as negative)
    assert!(KEYBOARD_DESCRIPTOR
        .windows(3)
        .any(|w| w == [0x26, KEYBOARD_MAX_USAGE, 0x00]));
}

/// A host ignores a usage the descriptor does not declare, so every key the host library can send
/// must be inside the declared range: every printable ASCII character on both layouts (the JIS
/// `_`, `\` and `|` are keys above 0x80, and were once left out), and every named key.
#[test]
fn every_character_and_key_the_host_can_send_is_declared() {
    for layout in [hid_serial::Layout::Us, hid_serial::Layout::Jis] {
        for c in (0x20u8..0x7F).map(char::from).chain(['\n', '\t']) {
            if let Some((_, usage)) = hid_serial::usage::char_tap(layout, c) {
                assert!(
                    usage <= KEYBOARD_MAX_USAGE,
                    "{c:?} on {layout:?} is usage {usage:#x}, above the declared {KEYBOARD_MAX_USAGE:#x}"
                );
            }
        }
        for name in [
            "enter",
            "esc",
            "tab",
            "space",
            "backspace",
            "delete",
            "insert",
            "home",
            "end",
            "pageup",
            "pagedown",
            "up",
            "down",
            "left",
            "right",
            "capslock",
            "numlock",
            "scrolllock",
            "printscreen",
            "pause",
            "menu",
            "zenkakuhankaku",
            "henkan",
            "muhenkan",
            "katakanahiragana",
            "eisu",
        ] {
            let (_, usage) = hid_serial::usage::combo_tap(layout, &name.parse().unwrap()).unwrap();
            assert!(usage <= KEYBOARD_MAX_USAGE, "{name} is usage {usage:#x}");
        }
    }
    // the JIS-only keys really are above the old limit of 0x73
    let (_, backslash_underscore) =
        hid_serial::usage::char_tap(hid_serial::Layout::Jis, '_').unwrap();
    assert_eq!(backslash_underscore, 0x87);
}

#[test]
fn the_mouse_input_report_is_exactly_seven_bytes() {
    let s = walk(MOUSE_DESCRIPTOR);
    assert_eq!(s.input_bits, 8 * MOUSE_REPORT_LEN as u32);
    // buttons (3), padding (5), X and Y (2 x 16), wheel (8), pan (8)
    assert_eq!(
        s.fields.iter().map(|f| f.0).collect::<Vec<_>>(),
        vec![3, 5, 32, 8, 8]
    );
    assert_eq!(s.output_bits, 0);
}

#[test]
fn the_mouse_range_matches_the_protocol() {
    let xy = walk(MOUSE_DESCRIPTOR).fields[2];
    assert_eq!((xy.1, xy.2), (0, MOUSE_MAX as i32), "X and Y run 0..=32767");
    // X and Y are absolute (Input flag bit 2 clear), the wheels are relative (set)
    let all = walk(MOUSE_DESCRIPTOR).fields;
    assert_eq!(all[2].3 & 0b100, 0, "X/Y absolute");
    assert_eq!(all[3].3 & 0b100, 0b100, "wheel relative");
    assert_eq!(all[4].3 & 0b100, 0b100, "pan relative");
}

#[test]
fn the_mouse_declares_the_axes_it_reports() {
    let usages: Vec<(u8, i32)> = items(MOUSE_DESCRIPTOR)
        .into_iter()
        .filter(|i| i.kind == 2 && i.tag == 0)
        .map(|i| (i.tag, i.value))
        .collect();
    let values: Vec<i32> = usages.iter().map(|u| u.1).collect();
    for expected in [0x01, 0x30, 0x31, 0x38, 0x238] {
        assert!(
            values.contains(&expected),
            "missing usage {expected:#x} in {values:x?}"
        );
    }
}

#[test]
fn keyboard_reports_put_the_modifiers_first_and_the_key_in_the_first_slot() {
    assert_eq!(keyboard_report(0x01, 0x06), [0x01, 0, 0x06, 0, 0, 0, 0, 0]);
    assert_eq!(keyboard_report(0, 0), KEYBOARD_RELEASED);
    assert_eq!(keyboard_report(0x08, 0), [0x08, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn mouse_reports_are_little_endian_and_clamped() {
    assert_eq!(
        mouse_report(0, 0x1234, 0x0567, 0, 0),
        [0, 0x34, 0x12, 0x67, 0x05, 0, 0]
    );
    assert_eq!(
        mouse_report(0x07, MOUSE_MAX, 0, 0, 0),
        [7, 0xFF, 0x7F, 0, 0, 0, 0]
    );
    // beyond the declared range the value is clamped, not wrapped
    assert_eq!(
        mouse_report(0, 40_000, 65_535, 0, 0),
        [0, 0xFF, 0x7F, 0xFF, 0x7F, 0, 0]
    );
    // only the three button bits survive
    assert_eq!(mouse_report(0xFF, 0, 0, 0, 0)[0], 0x07);
    // the wheels are signed bytes
    let r = mouse_report(0, 0, 0, -3, 5);
    assert_eq!((r[5], r[6]), (0xFD, 0x05));
}

#[test]
fn the_relative_mouse_input_report_is_exactly_four_bytes() {
    let s = walk(REL_MOUSE_DESCRIPTOR);
    assert_eq!(s.input_bits, 8 * REL_MOUSE_REPORT_LEN as u32);
    // three buttons (3 bits), five bits of padding, then X, Y and the wheel as bytes (24 bits)
    assert_eq!(
        s.fields.iter().map(|f| f.0).collect::<Vec<_>>(),
        vec![3, 5, 24]
    );
}

#[test]
fn relative_mouse_reports_carry_signed_bytes() {
    assert_eq!(rel_mouse_report(0x07, 1, -1, 0), [7, 1, 0xFF, 0]);
    assert_eq!(rel_mouse_report(0xFF, -128, 127, -5), [7, 0x80, 0x7F, 0xFB]);
}

#[test]
fn the_two_mice_share_one_interface_and_are_told_apart_by_report_id() {
    // Report ID items (0x85) of the combined descriptor, in order.
    let ids: Vec<u8> = items(&POINTER_DESCRIPTOR)
        .iter()
        .filter(|i| i.kind == 1 && i.tag == 8) // global item, tag 8: Report ID
        .map(|i| i.value as u8)
        .collect();
    assert_eq!(ids, vec![MOUSE_REPORT_ID, REL_MOUSE_REPORT_ID]);
    // Their input fields are both there: 56 bits for the absolute mouse, 32 for the relative.
    let s = walk(&POINTER_DESCRIPTOR);
    assert_eq!(
        s.input_bits,
        8 * MOUSE_REPORT_LEN as u32 + 8 * REL_MOUSE_REPORT_LEN as u32
    );
    // The longest write is the absolute mouse's report with its ID.
    assert_eq!(POINTER_REPORT_MAX, 1 + MOUSE_REPORT_LEN);
    const { assert!(POINTER_REPORT_MAX > REL_MOUSE_REPORT_LEN) };
}
