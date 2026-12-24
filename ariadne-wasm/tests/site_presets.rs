//! Verifies that all four presets shipped in `site/assets/workbench.js`
//! evaluate cleanly (or produce the intended source-spanned diagnostic)
//! through `ariadne-wasm` across 4x4, 8x8, and 16x16 bin grids.

const WORKBENCH_JS: &str = include_str!("../../site/assets/workbench.js");

fn extract_backtick_after(haystack: &str, anchor: &str) -> &'static str {
    let start_anchor = haystack
        .find(anchor)
        .unwrap_or_else(|| panic!("missing anchor: {anchor}"));
    let after = &haystack[start_anchor + anchor.len()..];
    let open = after
        .find('`')
        .unwrap_or_else(|| panic!("missing opening backtick after {anchor}"));
    let content = &after[open + 1..];
    let close = content
        .find('`')
        .unwrap_or_else(|| panic!("missing closing backtick after {anchor}"));
    // Safe static slice from WORKBENCH_JS
    let content_start = start_anchor + anchor.len() + open + 1;
    &WORKBENCH_JS[content_start..content_start + close]
}

fn payload(bins: usize, gamma: usize, lef: &str, def: &str) -> String {
    format!("===GRID_BINS===\n{bins}\n===WA_GAMMA===\n{gamma}\n===LEF===\n{lef}\n===DEF===\n{def}")
}

#[test]
fn all_four_workbench_presets_match_expected_physics_and_diagnostics() {
    let common_lef = extract_backtick_after(WORKBENCH_JS, "const COMMON_LEF =");
    let def_p1 = extract_backtick_after(WORKBENCH_JS, "id: \"datapath_routed\"");
    let def_p2 = extract_backtick_after(WORKBENCH_JS, "id: \"crossbar_hotspot\"");
    let def_p3 = extract_backtick_after(WORKBENCH_JS, "id: \"macro_channel_wa\"");
    let def_p4 = extract_backtick_after(WORKBENCH_JS, "id: \"lef_def_mismatch\"");

    for bins in [4, 8, 16] {
        // Preset 1: routed datapath
        let out1 = ariadne_wasm::evaluate_payload(&payload(bins, 500, common_lef, def_p1));
        assert!(out1.contains("\"ok\":true"), "preset 1 failed: {out1}");
        assert!(out1.contains("\"design\":\"alu4_datapath\""));
        assert!(out1.contains("\"vias\":[{\"name\":\"VIA"));
        assert!(out1.contains("\"unsupported\":{\"total\":0"));

        // Preset 2: congested crossbar hotspot
        let out2 = ariadne_wasm::evaluate_payload(&payload(bins, 500, common_lef, def_p2));
        assert!(out2.contains("\"ok\":true"), "preset 2 failed: {out2}");
        assert!(out2.contains("\"design\":\"crossbar_4x4_hotspot\""));
        assert!(out2.contains("\"unsupported\":{\"total\":0"));

        // Preset 3: dual-SRAM macro channel with WA analytical gradients
        let out3 = ariadne_wasm::evaluate_payload(&payload(bins, 500, common_lef, def_p3));
        assert!(out3.contains("\"ok\":true"), "preset 3 failed: {out3}");
        assert!(out3.contains("\"design\":\"dual_sram_channel\""));
        assert!(out3.contains("\"movable_cells\":12"));
        assert!(out3.contains("\"wa_force\":["));
    }

    // Check Preset 2 produces a > 1.0 RUDY congestion ratio on 8x8 grid.
    let out2_8 = ariadne_wasm::evaluate_payload(&payload(8, 500, common_lef, def_p2));
    let ratio_pos = out2_8
        .find("\"hotspots\":")
        .expect("hotspots section present");
    let first_ratio_key = out2_8[ratio_pos..]
        .find("\"ratio\":")
        .expect("first hotspot ratio present");
    let after_ratio = &out2_8[ratio_pos + first_ratio_key + 8..];
    let ratio_end = after_ratio.find('}').expect("closing hotspot brace");
    let top_ratio: f64 = after_ratio[..ratio_end]
        .parse()
        .expect("numeric hotspot ratio");
    assert!(
        top_ratio > 1.0,
        "expected Preset 2 peak RUDY > 1.0 overflow, got {top_ratio}"
    );

    // Preset 4: deliberate LEF/DEF mismatch + one-click repair verification.
    let out4 = ariadne_wasm::evaluate_payload(&payload(8, 500, common_lef, def_p4));
    assert!(out4.contains("\"ok\":false"));
    assert!(out4.contains("\"stage\":\"lef_def_validate\""));
    assert!(out4.contains("\"token\":\"NAND4_FAST_X8\""));

    let repaired_def = def_p4.replace("NAND4_FAST_X8", "NAND2_X1");
    let out4_repaired = ariadne_wasm::evaluate_payload(&payload(8, 500, common_lef, &repaired_def));
    assert!(
        out4_repaired.contains("\"ok\":true"),
        "repaired preset 4 should pass: {out4_repaired}"
    );
}
