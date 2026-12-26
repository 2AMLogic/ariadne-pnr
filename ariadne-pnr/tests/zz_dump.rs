#[path = "global_place/generate.rs"]
mod generate;
use ariadne_pnr::def;
use ariadne_pnr::place::global::{global_place, place, GlobalPlaceOptions};
use generate::{benchmark, library, Kind, Size};
use std::collections::BTreeMap;

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let mut quad: Vec<u8> = (0..4)
            .map(|k| TABLE[(n >> (6 * (3 - k))) as usize & 63])
            .collect();
        for c in quad.iter_mut().skip(chunk.len() + 1) {
            *c = b'=';
        }
        out.extend(quad);
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn dump() {
    let design = benchmark(Kind::Grid, Size::Hundreds, 7);
    let options = GlobalPlaceOptions { seed: 7, ..GlobalPlaceOptions::default() };
    let global = global_place(&design, &library(), &options).unwrap();
    let placed = place(&design, &library(), &options).unwrap();
    let sorted: BTreeMap<_, _> = global.targets.iter().collect();
    let mut targets = String::new();
    for (name, &(x, y)) in &sorted {
        targets.push_str(&format!("{name} {x} {y}\n"));
    }
    let def = def::write(&placed.legalized.design).unwrap();
    let mut out = String::from("\nBEGIN-BASELINE\n");
    for (name, text) in [
        ("global_place.json", global.telemetry.to_json()),
        ("place.json", placed.global.telemetry.to_json()),
        ("targets", targets),
        ("place.def", def),
    ] {
        out.push_str(&format!("FILE {name}\n"));
        let encoded = base64(text.as_bytes());
        for chunk in encoded.as_bytes().chunks(120) {
            out.push_str(std::str::from_utf8(chunk).unwrap());
            out.push('\n');
        }
        out.push_str("END-FILE\n");
    }
    out.push_str("END-BASELINE\n");
    panic!("{out}");
}
