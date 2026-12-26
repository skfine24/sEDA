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
    ("catalog_resistors.json", include_str!("../../../library/builtin/catalog_resistors.json")),
    ("catalog_capacitors.json", include_str!("../../../library/builtin/catalog_capacitors.json")),
    ("catalog_inductors.json", include_str!("../../../library/builtin/catalog_inductors.json")),
    ("catalog_diodes_leds.json", include_str!("../../../library/builtin/catalog_diodes_leds.json")),
    ("catalog_transistors.json", include_str!("../../../library/builtin/catalog_transistors.json")),
    ("catalog_power.json", include_str!("../../../library/builtin/catalog_power.json")),
    ("catalog_ics.json", include_str!("../../../library/builtin/catalog_ics.json")),
    ("catalog_connectors.json", include_str!("../../../library/builtin/catalog_connectors.json")),
    ("catalog_mechanical.json", include_str!("../../../library/builtin/catalog_mechanical.json")),
    ("catalog_drone_toy_fc.json", include_str!("../../../library/builtin/catalog_drone_toy_fc.json")),
    ("catalog_drone_esp32_2e.json", include_str!("../../../library/builtin/catalog_drone_esp32_2e.json")),
];
