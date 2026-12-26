//! Built-in component library embedded into the binary at build time.
//!
//! The same JSON files live in `library/builtin/` so users can inspect, copy
//! and extend them as external library parts.

pub const BUILTIN_FILES: &[(&str, &str)] = &[
    ("r_0603.json", include_str!("../../../library/builtin/r_0603.json")),
    ("c_0603.json", include_str!("../../../library/builtin/c_0603.json")),
    ("led_0603.json", include_str!("../../../library/builtin/led_0603.json")),
    ("conn_01x02.json", include_str!("../../../library/builtin/conn_01x02.json")),
    ("conn_01x04.json", include_str!("../../../library/builtin/conn_01x04.json")),
    ("ams1117_33.json", include_str!("../../../library/builtin/ams1117_33.json")),
    ("attiny85.json", include_str!("../../../library/builtin/attiny85.json")),
    ("stm32f103c8t6.json", include_str!("../../../library/builtin/stm32f103c8t6.json")),
    ("usb_c_16p.json", include_str!("../../../library/builtin/usb_c_16p.json")),
    ("mountinghole_3_2.json", include_str!("../../../library/builtin/mountinghole_3_2.json")),
    ("pwr_flag.json", include_str!("../../../library/builtin/pwr_flag.json")),
];
