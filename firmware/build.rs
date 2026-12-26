//! Puts `memory.x` on the linker's path, and turns `MODE` into the cfg of the test to build.

/// Each `MODE` and its cfg. No `MODE` builds the first, the MIDI SYNC receive test.
const MODES: [(&str, &str); 10] = [
    ("midi_sync", "midi_sync_mode"),
    ("midi_in", "midi_in_mode"),
    ("usb_midi", "usb_midi_mode"),
    ("usb_midi_send", "usb_midi_send_mode"),
    ("send", "send_mode"),
    ("display", "display_mode"),
    ("bpm", "bpm_mode"),
    ("nor", "nor_mode"),
    ("fram", "fram_mode"),
    ("switch", "switch_mode"),
];

fn main() {
    println!(
        "cargo:rustc-link-search={}",
        std::env::var("CARGO_MANIFEST_DIR").unwrap()
    );
    println!("cargo:rerun-if-env-changed=MODE");
    println!("cargo:rerun-if-env-changed=COUNT");
    for (_, cfg) in MODES {
        println!("cargo::rustc-check-cfg=cfg({cfg})");
    }

    let mode = std::env::var("MODE").unwrap_or_default();
    let mode = if mode.is_empty() { MODES[0].0 } else { &mode };
    match MODES.iter().find(|(name, _)| *name == mode) {
        Some((_, cfg)) => println!("cargo:rustc-cfg={cfg}"),
        None => {
            let names: Vec<_> = MODES.iter().map(|(name, _)| *name).collect();
            panic!("unknown MODE '{mode}', use one of: {}", names.join(", "));
        }
    }
}
